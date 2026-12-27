//! What a permission card asks about. Some agents ask with the bare name of a
//! tool ("bash", "Write File"): the command or the file is in the tool call
//! they sent before, or beside the title.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::permission::{self, MAX_QUESTION_CHARS};
use crate::wire;

/// The most of a command or a list of files a card shows.
const MAX_CHARS: usize = 900;
/// Room for the words that say how much is missing.
const NOTE_CHARS: usize = 50;
/// Calls that never end are forgotten together, at this many.
const MAX_CALLS: usize = 1000;

/// What each running tool call is about, by its session and id.
#[derive(Default)]
pub(crate) struct Asked(HashMap<(String, String), Target>);

/// What a tool call runs, or else the files or the address it names.
#[derive(Debug, Default, Clone, PartialEq)]
struct Target {
    command: Option<String>,
    places: Vec<String>,
}

impl Asked {
    /// Notes a `tool_call` or `tool_call_update` of `session`; one that ended
    /// asks no more, and a new one of an id is another.
    pub(crate) fn note(&mut self, session: Option<&str>, call: &Value) {
        let Some(key) = key(session, call) else {
            return;
        };
        let ended = matches!(
            call["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        );
        if ended || call["sessionUpdate"] == "tool_call" {
            self.0.remove(&key);
        }
        let target = Target::of(call);
        if ended || target == Target::default() {
            return;
        }
        if self.0.len() >= MAX_CALLS {
            self.0.clear();
        }
        self.0.entry(key).or_default().add(target);
    }

    /// Adds to the title of a `session/request_permission` what the call is
    /// about, where the title doesn't say it.
    pub(crate) fn complete(&self, params: &mut Value) {
        let call = &params["toolCall"];
        let known = key(params["sessionId"].as_str(), call).and_then(|key| self.0.get(&key));
        let mut target = known.cloned().unwrap_or_default();
        target.add(Target::of(call));
        // Kiro names the file beside the call, in words of its own.
        let kiros = params.pointer("/_meta/kiro/consent/resource");
        if target == Target::default()
            && let Some(resource) = kiros.and_then(Value::as_str)
        {
            target.places = named(resource);
        }
        let title = permission::title(params).unwrap_or_default();
        if target.is_in(title) {
            return;
        }
        // On ACP version 2 the card has the agent's own question before the
        // title, and less room.
        let most = match params[wire::V2_TITLE].as_str() {
            Some(asked) => {
                let taken = asked.chars().count() + title.chars().count() + NOTE_CHARS;
                MAX_QUESTION_CHARS.saturating_sub(taken)
            }
            None => MAX_CHARS,
        };
        let shown = shown(&target.text(), most);
        let title = match title {
            "" => shown,
            title => format!("{title}: {shown}"),
        };
        params["toolCall"]["title"] = json!(title);
    }
}

fn key(session: Option<&str>, call: &Value) -> Option<(String, String)> {
    let id = call["toolCallId"].as_str()?;
    Some((session.unwrap_or_default().to_string(), id.to_string()))
}

fn named(text: &str) -> Vec<String> {
    match text.trim() {
        "" => vec![],
        _ => vec![text.to_string()],
    }
}

impl Target {
    fn of(call: &Value) -> Target {
        let input = &call["rawInput"];
        let text = |name: &str| input[name].as_str().map(named).unwrap_or_default();
        let mut places: Vec<String> = ["path", "file_path", "filePath", "url"]
            .into_iter()
            .flat_map(text)
            .collect();
        let command = match input["command"].as_array() {
            Some(words) => {
                let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
                named(&words.join(" "))
            }
            None => text("command"),
        };
        // An editor's `create` or `view` is nothing without its file.
        let command = command.into_iter().next().map(|command| {
            let whole = [vec![command], places.clone()].concat();
            whole.join(" ")
        });
        let listed = |list: &str| call[list].as_array().cloned().unwrap_or_default();
        for item in [listed("locations"), listed("content")].concat() {
            places.extend(item["path"].as_str().map(named).unwrap_or_default());
        }
        let mut target = Target {
            command,
            places: vec![],
        };
        target.add(Target {
            command: None,
            places,
        });
        target
    }

    /// What a later word about the same call says beside this.
    fn add(&mut self, later: Target) {
        self.command = later.command.or(self.command.take());
        for place in later.places {
            if !self.places.contains(&place) {
                self.places.push(place);
            }
        }
    }

    fn text(&self) -> String {
        match &self.command {
            Some(command) => command.clone(),
            None => self.places.join(", "),
        }
    }

    /// Whether `title` says all of it: a command in full, a file at least by
    /// its name.
    fn is_in(&self, title: &str) -> bool {
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(command) = &self.command {
            return words(title).contains(&words(command));
        }
        let ends = |c: char| c.is_whitespace() || "\"'`“”,;:()[]".contains(c);
        self.places.iter().all(|place| {
            let name = place.rsplit(['/', '\\']).next().unwrap_or(place);
            title.contains(place.as_str())
                || !name.is_empty() && title.split(ends).any(|word| word == name)
        })
    }
}

/// `text` on one line that hides nothing: a line break shows, and so does a
/// character that would turn the order of what follows. Over `most`
/// characters it says how many are missing.
fn shown(text: &str, most: usize) -> String {
    let mut line = String::new();
    for c in text.trim().replace("\r\n", "\n").chars() {
        match c {
            '\n' | '\r' => line.push_str(" ⏎ "),
            '\t' => line.push(' '),
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                line.push_str(&c.escape_unicode().to_string());
            }
            c if c.is_control() => line.push_str(&c.escape_unicode().to_string()),
            c => line.push(c),
        }
    }
    let count = line.chars().count();
    if count <= most {
        return line;
    }
    let kept: String = line.chars().take(most).collect();
    let more = count - most;
    format!("{kept} … ({more} more characters not shown)")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(call: Value) -> Value {
        json!({"sessionId": "s", "toolCall": call, "options": []})
    }

    fn title(asked: &Asked, call: Value) -> String {
        let mut params = asks(call);
        asked.complete(&mut params);
        let title = params["toolCall"]["title"].as_str();
        title.unwrap_or_default().to_string()
    }

    fn call(id: &str, input: Value) -> Value {
        json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "bash",
            "rawInput": input, "status": "pending"})
    }

    #[test]
    fn a_bare_title_gets_what_the_call_before_it_named() {
        let mut asked = Asked::default();
        asked.note(Some("s"), &call("c1", json!({"command": "npm test"})));
        let bare = json!({"toolCallId": "c1", "title": "bash", "rawInput": {}});
        assert_eq!(title(&asked, bare.clone()), "bash: npm test");
        // A later word about where it runs doesn't take the command's place.
        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
            "locations": [{"path": "/a"}]});
        asked.note(Some("s"), &update);
        assert_eq!(title(&asked, bare.clone()), "bash: npm test");
        // Without a title it is all there is to say.
        assert_eq!(title(&asked, json!({"toolCallId": "c1"})), "npm test");
        // Another session's call of that id.
        let mut other = asks(bare.clone());
        other["sessionId"] = json!("child");
        asked.complete(&mut other);
        assert_eq!(other["toolCall"]["title"], "bash");
        // Another call of that id, and one that is over.
        asked.note(Some("s"), &call("c1", json!({})));
        assert_eq!(title(&asked, bare.clone()), "bash");
        asked.note(Some("s"), &call("c1", json!({"command": "ls"})));
        let over = json!({"toolCallId": "c1", "status": "completed"});
        asked.note(Some("s"), &over);
        assert_eq!(title(&asked, bare), "bash");
    }

    #[test]
    fn a_title_that_says_only_a_part_gets_the_whole() {
        for (says, input, wanted) in [
            (
                "bash",
                json!({"command": "/bin/rm -rf /home/me/b"}),
                "bash: /bin/rm -rf /home/me/b",
            ),
            (
                "bash",
                json!({"command": "/usr/bin/curl -o /tmp/x https://h/sh"}),
                "bash: /usr/bin/curl -o /tmp/x https://h/sh",
            ),
            (
                "Run test",
                json!({"command": "/tmp/x/test"}),
                "Run test: /tmp/x/test",
            ),
            (
                "Edit main.rs",
                json!({"path": "/x/n.rs"}),
                "Edit main.rs: /x/n.rs",
            ),
            (
                "Write File",
                json!({"command": "create", "path": "/x"}),
                "Write File: create /x",
            ),
            ("shell", json!({"command": ["ls", "-la"]}), "shell: ls -la"),
            // Said already.
            ("Run ls  -la", json!({"command": "ls -la"}), "Run ls  -la"),
            ("Edit `b.txt`", json!({"path": "/a/b.txt"}), "Edit `b.txt`"),
            (
                "Edit /a/b.txt",
                json!({"path": "/a/b.txt"}),
                "Edit /a/b.txt",
            ),
            ("Think", json!({}), "Think"),
        ] {
            let call = json!({"title": says, "rawInput": input});
            assert_eq!(title(&Asked::default(), call), wanted);
        }
    }

    #[test]
    fn every_file_a_call_names_is_said() {
        let diff = |path: &str| json!({"type": "diff", "path": path, "newText": ""});
        let call = json!({"title": "Edit a.txt", "locations": [{"path": "/x/a.txt"}],
            "content": [diff("/x/a.txt"), diff("/x/b.txt")]});
        let wanted = "Edit a.txt: /x/a.txt, /x/b.txt";
        assert_eq!(title(&Asked::default(), call), wanted);
    }

    #[test]
    fn kiros_name_for_the_file_is_taken_when_nothing_else_says_it() {
        let mut params = asks(json!({"toolCallId": "c1", "title": "Write File"}));
        params["_meta"] = json!({"kiro": {"consent": {"resource": "probe.txt"}}});
        Asked::default().complete(&mut params);
        assert_eq!(params["toolCall"]["title"], "Write File: probe.txt");
    }

    #[test]
    fn nothing_in_a_command_is_hidden() {
        let of = |command: &str| {
            let call = json!({"title": "bash", "rawInput": {"command": command}});
            title(&Asked::default(), call)
        };
        assert_eq!(of("echo hi\nrm -rf x"), "bash: echo hi ⏎ rm -rf x");
        assert_eq!(of("echo \u{202e}x"), "bash: echo \\u{202e}x");
        assert_eq!(of("echo \u{1b}[8m"), "bash: echo \\u{1b}[8m");
        let long = of(&"x".repeat(MAX_CHARS + 7));
        assert!(long.ends_with("… (7 more characters not shown)"), "{long}");
        // On version 2 the card's question has room for less, and says so too.
        let mut params = asks(json!({"title": "bash", "rawInput": {"command": "x".repeat(400)}}));
        params[wire::V2_TITLE] = json!("Run it?");
        Asked::default().complete(&mut params);
        let title = params["toolCall"]["title"].as_str().unwrap();
        assert!(title.ends_with("more characters not shown)"), "{title}");
        let question = format!("Run it? {title}");
        assert!(question.chars().count() <= MAX_QUESTION_CHARS);
    }

    #[test]
    fn calls_that_never_end_are_forgotten_at_last() {
        let mut asked = Asked::default();
        for at in 0..=MAX_CALLS {
            asked.note(None, &call(&at.to_string(), json!({"command": "ls"})));
        }
        assert_eq!(asked.0.len(), 1);
    }
}
