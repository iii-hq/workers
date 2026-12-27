//! What a permission card asks about. Some agents ask with the bare name of a
//! tool ("bash", "Write File"): the command or the file is in the tool call
//! they sent before, or beside the title.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::permission::{self, single_line};

/// The most of a command or a list of files a card shows.
const MAX_CHARS: usize = 900;

/// What each running tool call is about, by its session and id.
#[derive(Default)]
pub(crate) struct Asked(HashMap<(String, String), String>);

impl Asked {
    /// Notes a `tool_call` or `tool_call_update` of `session`; one that ended
    /// asks no more.
    pub(crate) fn note(&mut self, session: Option<&str>, call: &Value) {
        let Some(key) = key(session, call) else {
            return;
        };
        match call["status"].as_str() {
            Some("completed" | "failed" | "cancelled") => drop(self.0.remove(&key)),
            _ => {
                if let Some(target) = target(call) {
                    self.0.insert(key, target);
                }
            }
        }
    }

    /// Adds to the title of a `session/request_permission` what the call is
    /// about, where the title doesn't say it.
    pub(crate) fn complete(&self, params: &mut Value) {
        let session = params["sessionId"].as_str();
        let call = &params["toolCall"];
        let known = || self.0.get(&key(session, call)?).cloned();
        // Kiro names the file beside the call, in words of its own.
        let kiros = || {
            let resource = params.pointer("/_meta/kiro/consent/resource")?.as_str()?;
            (!resource.trim().is_empty()).then(|| resource.to_string())
        };
        let (Some(title), Some(target)) = (
            permission::title(params).map(str::to_string),
            target(call).or_else(known).or_else(kiros),
        ) else {
            return;
        };
        if !says(&title, &target) {
            params["toolCall"]["title"] = json!(format!("{title}: {}", shown(&target)));
        }
    }
}

fn key(session: Option<&str>, call: &Value) -> Option<(String, String)> {
    let id = call["toolCallId"].as_str()?;
    Some((session.unwrap_or_default().to_string(), id.to_string()))
}

/// The command a call runs, or else the files or the address it names.
fn target(call: &Value) -> Option<String> {
    let input = &call["rawInput"];
    let first = |names: &[&str]| {
        let mut texts = names.iter().filter_map(|name| input[*name].as_str());
        texts
            .find(|text| !text.trim().is_empty())
            .map(str::to_string)
    };
    if let Some(command) = first(&["command"]) {
        return Some(command);
    }
    let locations = call["locations"].as_array().into_iter().flatten();
    let mut paths: Vec<&str> = locations.filter_map(|l| l["path"].as_str()).collect();
    paths.dedup();
    match paths.is_empty() {
        true => first(&["path", "file_path", "filePath", "url"]),
        false => Some(paths.join(", ")),
    }
}

/// Whether `title` names `target`, a file also by its name alone.
fn says(title: &str, target: &str) -> bool {
    let on_one_line = single_line(target, usize::MAX);
    let named = |path: &str| {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        !name.is_empty() && title.contains(name)
    };
    title.contains(on_one_line.as_str())
        || !on_one_line.contains(' ') && named(&on_one_line)
        || on_one_line
            .split(", ")
            .all(|path| path.starts_with('/') && named(path))
}

fn shown(target: &str) -> String {
    let line = single_line(target, usize::MAX);
    let more = line.chars().count().saturating_sub(MAX_CHARS);
    match more {
        0 => line,
        more => {
            let kept = single_line(&line, MAX_CHARS);
            format!("{kept} … ({more} more characters not shown)")
        }
    }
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
        params["toolCall"]["title"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_bare_title_gets_what_the_call_before_it_named() {
        let mut asked = Asked::default();
        let call = |input: Value| {
            json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "bash",
                "rawInput": input, "status": "pending"})
        };
        asked.note(Some("s"), &call(json!({"command": "npm test\n --all"})));
        let bare = json!({"toolCallId": "c1", "title": "bash", "rawInput": {}});
        assert_eq!(title(&asked, bare.clone()), "bash: npm test  --all");
        // Another session's call of that id, and one that is over.
        let mut other = asks(bare.clone());
        other["sessionId"] = json!("child");
        asked.complete(&mut other);
        assert_eq!(other["toolCall"]["title"], "bash");
        let over = json!({"toolCallId": "c1", "status": "completed"});
        asked.note(Some("s"), &over);
        assert_eq!(title(&asked, bare), "bash");
    }

    #[test]
    fn a_requests_own_words_come_first() {
        let asked = Asked::default();
        for (call, wanted) in [
            (
                json!({"title": "Write File", "locations": [{"path": "/a/b.txt"}]}),
                "Write File: /a/b.txt",
            ),
            (
                json!({"title": "Write File", "rawInput": {"path": "b.txt"}}),
                "Write File: b.txt",
            ),
            (
                json!({"title": "Edit", "locations": [{"path": "/a"}, {"path": "/b"}]}),
                "Edit: /a, /b",
            ),
            // Said already, in full or by the file's name.
            (
                json!({"title": "Edit b.txt", "locations": [{"path": "/a/b.txt"}]}),
                "Edit b.txt",
            ),
            (
                json!({"title": "Run ls -la", "rawInput": {"command": "ls -la"}}),
                "Run ls -la",
            ),
            // A command is never shortened to its last part.
            (
                json!({"title": "Run in b", "rawInput": {"command": "rm -r /a/b"}}),
                "Run in b: rm -r /a/b",
            ),
            (json!({"title": "Think"}), "Think"),
        ] {
            assert_eq!(title(&asked, call), wanted);
        }
    }

    #[test]
    fn kiros_name_for_the_file_is_taken_when_nothing_else_says_it() {
        let mut params = asks(json!({"toolCallId": "c1", "title": "Write File"}));
        params["_meta"] = json!({"kiro": {"consent": {"resource": "probe.txt"}}});
        Asked::default().complete(&mut params);
        assert_eq!(params["toolCall"]["title"], "Write File: probe.txt");
    }

    #[test]
    fn a_long_command_says_that_it_is_cut() {
        let command = "x".repeat(MAX_CHARS + 7);
        let call = json!({"title": "bash", "rawInput": {"command": command}});
        let title = title(&Asked::default(), call);
        assert!(
            title.ends_with("… (7 more characters not shown)"),
            "{title}"
        );
    }
}
