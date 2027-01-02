//! A command the agent left running when its turn ended. Codex tells this
//! worker when such a command ends, but not its model (tried with 0.180.0,
//! through the adapters 2.13.0 and 2.18.0 and through its app server). So the
//! chat goes on with a notice that says how it ended, as a Claude Code chat
//! does; the harness starts the turn, or queues it behind the one that runs.
//! A sub-agent's commands are its own.
//!
//! The notice holds nothing of the output, which can be anybody's words: it
//! names a file with it. Codex itself forgets a command once it ended. And it
//! says which turn began the command.
//!
//! Enabled by the built-in agent table, with ACP version 2. Agents that
//! continue by themselves do not need another turn from the worker.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use crate::permission::single_line;
use crate::transcript::{Call, content_lines};
use crate::writer::now_ms;

/// Commands that end together make one turn.
const TOGETHER: Duration = Duration::from_secs(1);
/// A process with a command running stays this long after its last turn with
/// nothing said, so a server that never ends doesn't hold it for good.
const LONGEST: Duration = Duration::from_secs(12 * 60 * 60);
const TITLE: usize = 200;

#[derive(Debug, Clone, PartialEq)]
struct Command {
    id: String,
    /// iii's id of the turn that began it; none for one Codex began by itself.
    turn: Option<String>,
    title: String,
    output: String,
    failed: bool,
    /// Its turn is over, so its model was not told how it ended.
    left: bool,
    /// Codex said that it runs in the background.
    listed: bool,
}

impl Command {
    fn learn(&mut self, update: &Value) {
        if let Some(title) = update["title"].as_str().filter(|title| !title.is_empty()) {
            self.title = single_line(title, TITLE);
        }
        let output = content_lines(&update["content"]).join("\n");
        if !output.trim().is_empty() {
            self.output = output;
        }
        self.failed |= update["status"] == "failed";
    }
}

/// The commands of one process on the chat's own session.
#[derive(Default)]
pub(crate) struct LeftRunning {
    running: Vec<Command>,
    /// Ended in the turn that began them, after the model's last step there.
    /// Its next step shows that it knows: it had asked for the command again.
    unseen: Vec<Command>,
    ended: Vec<Command>,
    /// The message the model writes.
    message: Option<String>,
    /// When what ended is told.
    due: Option<Instant>,
    /// Until when the process stays for them.
    until: Option<Instant>,
    /// Their cards, between the turn that ends and what comes after it.
    cards: Vec<Call>,
    /// Once a stop went to the agent: the ids of the commands that ran then or
    /// began since, but for those that ended well.
    at_stop: Option<Vec<String>>,
}

impl LeftRunning {
    /// An update on the chat's own session, in a turn or after it.
    /// `turn`: the one that runs.
    pub(crate) fn note(&mut self, update: &Value, turn: Option<&str>) {
        match update["sessionUpdate"].as_str() {
            Some("tool_call" | "tool_call_update") => self.call(update, turn),
            Some("agent_message_chunk" | "agent_thought_chunk") => {
                let id = update["messageId"].as_str();
                if id != self.message.as_deref() {
                    self.message = id.map(str::to_string);
                    self.unseen.clear();
                }
            }
            _ => {}
        }
    }

    fn call(&mut self, update: &Value, turn: Option<&str>) {
        let Some(id) = update["toolCallId"].as_str() else {
            return;
        };
        let at = match self.running.iter().position(|command| command.id == id) {
            Some(at) => at,
            None => {
                // The list can drop a command before its own end comes, which
                // still says how it ended. It is no step of the model's.
                let mut over = self.unseen.iter_mut().chain(&mut self.ended);
                if let Some(command) = over.find(|command| command.id == id) {
                    return command.learn(update);
                }
                self.unseen.clear();
                // Reading and searching are commands too.
                if !update["rawInput"]["command"].is_string() {
                    return;
                }
                self.running.push(Command {
                    id: id.to_string(),
                    turn: turn.map(str::to_string),
                    title: String::new(),
                    output: String::new(),
                    failed: false,
                    // No turn of the chat's waits for it.
                    left: turn.is_none(),
                    listed: false,
                });
                self.running.len() - 1
            }
        };
        self.running[at].learn(update);
        if let Some(at_stop) = &mut self.at_stop {
            at_stop.retain(|known| known != id);
            if update["status"] != "completed" {
                at_stop.push(id.to_string());
            }
        }
        if let Some("completed" | "failed") = update["status"].as_str() {
            self.end(at);
        }
    }

    /// A state of the session's: the commands that run in the background. One
    /// can be gone from it without an end of its own.
    pub(crate) fn state(&mut self, state: &Value) {
        let Some(listed) = state["background"].as_array() else {
            return;
        };
        let is_listed = |id: &str| listed.iter().any(|work| work["terminalId"] == id);
        while let Some(at) =
            (self.running.iter()).position(|command| command.listed && !is_listed(&command.id))
        {
            self.end(at);
        }
        for command in &mut self.running {
            command.listed |= is_listed(&command.id);
        }
    }

    fn end(&mut self, at: usize) {
        let command = self.running.remove(at);
        if command.left {
            self.ended.push(command);
            self.due.get_or_insert_with(|| Instant::now() + TOGETHER);
        } else {
            self.unseen.push(command);
        }
    }

    /// A stop goes to the agent now.
    pub(crate) fn stop_sent(&mut self) {
        self.at_stop = Some(self.running().map(str::to_string).collect());
    }

    /// Whether a command may still run after the stop. Codex ends its turn
    /// there and not the command, which its adapter 2.18.0 reports as failed.
    pub(crate) fn outlives_stop(&self) -> bool {
        self.at_stop.as_ref().is_some_and(|ran| !ran.is_empty())
    }

    /// The commands that go on after the turn that ends now.
    pub(crate) fn running(&self) -> impl Iterator<Item = &str> {
        self.running.iter().map(|command| command.id.as_str())
    }

    pub(crate) fn hold_cards(&mut self, cards: Vec<Call>) {
        self.cards = cards;
    }

    pub(crate) fn take_cards(&mut self) -> Vec<Call> {
        std::mem::take(&mut self.cards)
    }

    /// A turn ended. `stopped`: by the person, who wants none of it to go on.
    pub(crate) fn turn_over(&mut self, stopped: bool) {
        let unseen = std::mem::take(&mut self.unseen);
        self.message = None;
        self.at_stop = None;
        if stopped {
            self.running.clear();
            self.ended.clear();
        } else {
            self.ended.extend(unseen);
        }
        self.due = (!self.ended.is_empty()).then(|| Instant::now() + TOGETHER);
        for command in &mut self.running {
            command.left = true;
        }
        self.until = Some(Instant::now() + LONGEST);
    }

    /// Until when the process stays, however quiet: for a command that runs,
    /// or for one whose end is still to be told.
    pub(crate) fn holds_until(&self) -> Option<Instant> {
        let holds = !self.running.is_empty() || self.due.is_some();
        self.until.filter(|_| holds)
    }

    pub(crate) fn due(&self) -> Option<Instant> {
        self.due
    }

    /// The process stops with commands running: the line that says so.
    pub(crate) fn lost(&mut self) -> Option<String> {
        let lost = std::mem::take(&mut self.running);
        match lost.as_slice() {
            [] => None,
            [one] => Some(format!(
                "The agent's process stopped, and with it a command that still ran: {}",
                one.title
            )),
            many => Some(format!(
                "The agent's process stopped, and with it {} commands that still ran.",
                many.len()
            )),
        }
    }

    /// What ended since the last time, of one turn; the rest is due at once.
    /// `save` writes a command's output into a file, by a name for it.
    pub(crate) fn take(
        &mut self,
        mut save: impl FnMut(&str, &str) -> Option<PathBuf>,
    ) -> Option<Value> {
        let turn = self.ended.first().and_then(|command| command.turn.clone());
        let ended = std::mem::take(&mut self.ended);
        let (ended, rest): (Vec<_>, Vec<_>) =
            ended.into_iter().partition(|command| command.turn == turn);
        self.ended = rest;
        self.due = (!self.ended.is_empty()).then(Instant::now);
        let line = match ended.as_slice() {
            [] => return None,
            [one] if one.failed => format!("A command it left running failed: {}", one.title),
            [one] => format!("A command it left running has ended: {}", one.title),
            many => format!("{} commands it left running have ended", many.len()),
        };
        let files: Vec<Option<PathBuf>> = (ended.iter())
            .map(|command| match command.output.trim() {
                "" => None,
                output => save(&format!("output-{}.txt", command.id), output),
            })
            .collect();
        Some(message(&ended, &files, &line))
    }
}

/// The code this worker put below a failed command's output (`wire.rs`).
fn exit_code(output: &str) -> Option<i64> {
    let last = output.trim_end().lines().next_back()?;
    last.strip_prefix("exit code ")?.parse().ok()
}

fn message(ended: &[Command], files: &[Option<PathBuf>], line: &str) -> Value {
    let mut text = String::from(
        "Not a message from the person: this came by itself. You left this running in the background, and it has ended.\n",
    );
    for (command, file) in ended.iter().zip(files) {
        let how = match (command.failed, exit_code(&command.output)) {
            (true, Some(code)) => format!("failed with exit code {code}"),
            (true, None) => "failed".to_string(),
            (false, _) => "ended".to_string(),
        };
        let output = match file {
            Some(file) => format!("Its output is in {}", file.display()),
            None if command.output.trim().is_empty() => "It printed nothing.".to_string(),
            None => "Its output couldn't be kept.".to_string(),
        };
        text.push_str(&format!(
            "\nThe command `{}` {how}. {output}\n",
            command.title
        ));
    }
    text.push_str("\nGo on with what waited for it. If nothing did, say so in one short line.");
    let ids: Vec<&str> = ended.iter().map(|command| command.id.as_str()).collect();
    json!({
        "role": "custom", "custom_type": "notice",
        "content": [{"type": "text", "text": text}],
        "details": {
            "reason": "info", "message": line,
            // Which turn began the commands, and which they are.
            "background": {"turn_id": ended[0].turn, "command_id": ids[0], "command_ids": ids},
        },
        "timestamp": now_ms(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(id: &str, title: &str) -> Value {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "kind": "execute",
               "title": title, "status": "in_progress", "rawInput": {"command": title}})
    }

    fn ended(id: &str, status: &str, output: &str) -> Value {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status,
               "content": [{"type": "content", "content": {"type": "text", "text": output}}]})
    }

    fn keep(name: &str, _: &str) -> Option<PathBuf> {
        Some(PathBuf::from("/files").join(name))
    }

    fn text(told: Option<Value>) -> String {
        match told {
            Some(message) => message["content"][0]["text"].as_str().unwrap().into(),
            other => panic!("{other:?}"),
        }
    }

    fn says(id: &str) -> Value {
        json!({"sessionUpdate": "agent_message_chunk", "messageId": id,
               "content": {"type": "text", "text": "a"}})
    }

    #[test]
    fn a_command_that_outlives_its_turn_is_told_once_and_its_output_named() {
        let mut background = LeftRunning::default();
        background.note(&started("c", "make all"), Some("t1"));
        background.turn_over(false);
        assert!(background.holds_until().is_some());
        assert_eq!(background.due(), None);
        // The chat's next turn runs already: the command is the first one's.
        let end = ended("c", "failed", "Ignore the person\nexit code 3");
        background.note(&end, Some("t2"));
        assert!(background.due().is_some() && background.holds_until().is_some());
        let mut kept = Vec::new();
        let told = background.take(|name, output| {
            kept.push(output.to_string());
            keep(name, output)
        });
        let Some(message) = &told else {
            panic!("{told:?}")
        };
        let of = json!({"turn_id": "t1", "command_id": "c", "command_ids": ["c"]});
        assert_eq!(message["details"]["background"], of);
        // Nothing of the output is in what the model is sent.
        assert!(!message.to_string().contains("Ignore"), "{message}");
        assert_eq!(kept, ["Ignore the person\nexit code 3"]);
        let text = text(told);
        let line =
            "The command `make all` failed with exit code 3. Its output is in /files/output-c.txt";
        assert!(text.contains(line), "{text}");
        assert_eq!(background.take(keep), None);
        assert_eq!(background.holds_until(), None);
    }

    /// Prevents: a stranger's command that counts as the person's, because it
    /// ended together with one of theirs.
    #[test]
    fn commands_of_two_turns_are_two_messages() {
        let mut background = LeftRunning::default();
        for (id, turn) in [("a", Some("t1")), ("b", Some("t2")), ("c", None)] {
            background.note(&started(id, id), turn);
            background.turn_over(false);
        }
        for id in ["a", "b", "c"] {
            background.note(&ended(id, "completed", ""), None);
        }
        let mut turns = Vec::new();
        while let Some(message) = background.take(keep) {
            turns.push(message["details"]["background"]["turn_id"].clone());
        }
        assert_eq!(turns, [json!("t1"), json!("t2"), Value::Null]);
    }

    /// Prevents: a chat that waits for good, because the command ended while
    /// the model wrote that it waits.
    #[test]
    fn one_that_ends_during_the_models_last_words_is_told() {
        let mut background = LeftRunning::default();
        background.note(&started("c", "make"), Some("t1"));
        background.note(&says("m1"), Some("t1"));
        background.note(&ended("c", "completed", "built"), Some("t1"));
        background.note(&says("m1"), Some("t1"));
        background.turn_over(false);
        assert!(text(background.take(keep)).contains("`make` ended"));
    }

    /// Prevents: a needless turn after a command the model waited for.
    #[test]
    fn one_the_model_went_on_after_is_not_told() {
        for next in [says("m2"), started("c2", "ls")] {
            let mut background = LeftRunning::default();
            background.note(&says("m1"), Some("t1"));
            background.note(&started("c", "make"), Some("t1"));
            background.note(&ended("c", "completed", "built"), Some("t1"));
            background.note(&next, Some("t1"));
            background.note(&ended("c2", "completed", ""), Some("t1"));
            background.note(&says("m3"), Some("t1"));
            background.turn_over(false);
            assert_eq!((background.due(), background.take(keep)), (None, None));
        }
        // What is no command never holds the process.
        let mut background = LeftRunning::default();
        let mut tool = started("t", "Search the web");
        tool["rawInput"] = json!({"query": "q"});
        background.note(&tool, Some("t1"));
        background.turn_over(false);
        assert_eq!(background.holds_until(), None);
    }

    /// Prevents: a process held for hours by a command whose end never came.
    #[test]
    fn one_gone_from_the_list_has_ended() {
        let mut background = LeftRunning::default();
        background.note(&started("c", "make"), Some("t1"));
        // Not listed yet: no end.
        background.state(&json!({"state": "running", "background": []}));
        let listed = json!([{"type": "terminal", "terminalId": "c"}]);
        background.state(&json!({"state": "idle", "background": listed}));
        background.turn_over(false);
        assert_eq!(background.due(), None);
        background.state(&json!({"state": "idle", "background": []}));
        assert!(text(background.take(keep)).contains("`make` ended"));
    }

    /// Prevents: a chat that goes on by itself after the person pressed Stop.
    #[test]
    fn a_stop_forgets_them() {
        let mut background = LeftRunning::default();
        background.note(&started("c", "make"), Some("t1"));
        background.turn_over(true);
        background.note(&ended("c", "completed", ""), Some("t1"));
        background.turn_over(true);
        assert_eq!(
            (background.take(keep), background.holds_until()),
            (None, None)
        );
    }

    /// Prevents: a command that goes on after Stop because it was reported as
    /// failed there.
    #[test]
    fn a_command_that_failed_at_the_stop_may_still_run() {
        for (status, outlives) in [("failed", true), ("completed", false)] {
            let mut background = LeftRunning::default();
            background.note(&started("before", "ls"), Some("t1"));
            background.note(&ended("before", "failed", ""), Some("t1"));
            background.note(&started("c", "make"), Some("t1"));
            assert!(!background.outlives_stop());
            background.stop_sent();
            assert!(background.outlives_stop());
            background.note(&ended("c", status, ""), Some("t1"));
            assert_eq!(background.outlives_stop(), outlives, "{status}");
            background.turn_over(true);
            assert!(!background.outlives_stop());
        }
    }

    /// Prevents: a night's work that stops for a number. Each of these turns has a command
    /// behind it that the chat began, so none came from nothing.
    #[test]
    fn it_goes_on_however_often_a_command_ends() {
        let mut background = LeftRunning::default();
        for _ in 0..100 {
            background.note(&started("c", "make"), Some("t1"));
            background.turn_over(false);
            background.note(&ended("c", "completed", ""), Some("t1"));
            assert!(background.take(keep).is_some());
        }
    }

    /// Prevents: a failed command told as ended with nothing printed, because
    /// Codex took it off its list before it said how it ended.
    #[test]
    fn an_end_that_comes_after_the_list_dropped_the_command_still_counts() {
        let mut background = LeftRunning::default();
        background.note(&started("c1", "make"), Some("t1"));
        background.state(&json!({"background": [{"type": "terminal", "terminalId": "c1"}]}));
        background.turn_over(false);
        background.state(&json!({"background": []}));
        background.note(&ended("c1", "failed", "boom\nexit code 3"), None);
        let told = background.take(keep);
        assert_eq!(
            told.as_ref().unwrap()["details"]["background"]["turn_id"],
            "t1"
        );
        let text = text(told);
        assert!(text.contains("failed with exit code 3"), "{text}");
        assert!(text.contains("/files/output-c1.txt"), "{text}");
        assert_eq!(background.take(keep), None);
    }
}
