//! What a permission card asks about. Some agents ask with the bare name of a
//! tool ("bash", "Write File"): the command or the file is in the tool call
//! they sent before, or beside the title.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use crate::permission;
use crate::wire;

/// The most of a title, a command or a list of files a card shows. Of a
/// longer one it shows the start and the end.
const MAX_CHARS: usize = 4000;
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
    /// Where a command runs, and the folders it reaches outside the project.
    folders: Vec<String>,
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
    /// about, where the title doesn't say it, and shows what hides in it. The
    /// chat's own folder, `home` by each of its paths, goes without saying.
    pub(crate) fn complete(&self, params: &mut Value, home: &[&Path]) {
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
        let mut says = shown(title);
        if !target.is_in(title, home) {
            let about = shown(&target.text());
            says = match title {
                "" => about,
                _ => format!("{says}: {about}"),
            };
        }
        // Also one the title has somewhere: that it runs there is more.
        let folders = target.folders.iter();
        let folders = folders.filter(|folder| !home.contains(&Path::new(folder)));
        let folders: Vec<&str> = folders.map(String::as_str).collect();
        if !folders.is_empty() {
            let word = if folders.len() == 1 {
                "folder"
            } else {
                "folders"
            };
            says = format!("{says} ({word}: {})", shown(&folders.join(", ")));
        }
        if !says.is_empty() {
            params["toolCall"]["title"] = json!(says);
        }
        // The agent's own question, on ACP version 2.
        if let Some(asked) = params[wire::V2_TITLE].as_str() {
            params[wire::V2_TITLE] = json!(shown(asked));
        }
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
        let mut places: Vec<String> = ["path", "file_path", "filePath", "filepath", "url"]
            .into_iter()
            .flat_map(text)
            .collect();
        let command = match input["command"].as_array() {
            Some(words) => {
                let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
                match words[..] {
                    // What a shell is given to run is the command.
                    [shell, "-c" | "-lc", command] if shell.ends_with("sh") => named(command),
                    _ => named(&words.join(" ")),
                }
            }
            None => text("command"),
        };
        let mut folders = [text("workdir"), text("cwd")].concat();
        let reached = input["directories"].as_array().into_iter().flatten();
        folders.extend(reached.filter_map(Value::as_str).flat_map(named));
        // An editor's `create` or `view` is nothing without its file.
        let command = command.into_iter().next().map(|command| {
            let whole = [vec![command], places.clone()].concat();
            whole.join(" ")
        });
        let listed = |list: &str| call[list].as_array().cloned().unwrap_or_default();
        for item in [listed("locations"), listed("content")].concat() {
            places.extend(item["path"].as_str().map(named).unwrap_or_default());
        }
        let mut target = Target::default();
        target.add(Target {
            command,
            places,
            folders,
        });
        target
    }

    /// What a later word about the same call says beside this.
    fn add(&mut self, later: Target) {
        self.command = later.command.or(self.command.take());
        let more = [
            (&mut self.places, later.places),
            (&mut self.folders, later.folders),
        ];
        for (all, more) in more {
            for one in more {
                if !all.contains(&one) {
                    all.push(one);
                }
            }
        }
    }

    fn text(&self) -> String {
        match &self.command {
            Some(command) => command.clone(),
            None => self.places.join(", "),
        }
    }

    /// Whether `title` says it, the folders aside: a command in full, a file of
    /// the chat's folder at least by a name no other of them has.
    fn is_in(&self, title: &str, home: &[&Path]) -> bool {
        if let Some(command) = &self.command {
            return holds(title, command);
        }
        let name = |place: &str| -> String {
            let name = place
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next();
            name.unwrap_or(place).to_string()
        };
        self.places.iter().all(|place| {
            let own = name(place);
            let alone = self.places.iter().filter(|p| name(p) == own).count() == 1;
            let path = Path::new(place);
            let near = path.is_relative() || home.iter().any(|home| path.starts_with(home));
            holds(title, place) || alone && near && holds(title, &own)
        })
    }
}

/// Whether `text` stands in `title` by itself, not as a part of another word
/// or path. How they are spaced makes no difference, where a line ends does.
fn holds(title: &str, text: &str) -> bool {
    let line = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    let spaced = |text: &str| text.trim().lines().map(line).collect::<Vec<_>>().join("\n");
    let (title, text) = (spaced(title), spaced(text));
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || "/\\_-.~$".contains(c));
    !text.is_empty()
        && title.match_indices(&text).any(|(at, _)| {
            let after = title[at + text.len()..].chars().next();
            !part(title[..at].chars().next_back()) && !part(after)
        })
}

/// `text` on one line that hides nothing: a line break shows, and so does a
/// character nobody sees or that turns the order of what follows. A long one
/// says where how much is missing, and keeps its end: what a command does last
/// can be what matters.
fn shown(text: &str) -> String {
    let mut line = String::new();
    for c in text.trim().replace("\r\n", "\n").chars() {
        match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => line.push_str(" ⏎ "),
            '\t' => line.push(' '),
            c if c.is_control() || unseen(c) => line.push_str(&c.escape_unicode().to_string()),
            c => line.push(c),
        }
    }
    let more = line.chars().count().saturating_sub(MAX_CHARS);
    if more == 0 {
        return line;
    }
    let half = MAX_CHARS / 2;
    let start: String = line.chars().take(half).collect();
    let end: String = line.chars().skip(half + more).collect();
    format!("{start} … ({more} characters here are not shown) … {end}")
}

/// Unicode's format characters and fillers that draw nothing.
fn unseen(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/me/project";

    fn home() -> [&'static Path; 2] {
        [Path::new("/home/link"), Path::new(HOME)]
    }

    fn asks(call: Value) -> Value {
        json!({"sessionId": "s", "toolCall": call, "options": []})
    }

    fn title(asked: &Asked, call: Value) -> String {
        let mut params = asks(call);
        asked.complete(&mut params, &home());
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
        asked.complete(&mut other, &home());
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
            ("Edit `b.txt`", json!({"path": "src/b.txt"}), "Edit `b.txt`"),
            (
                "Edit b.txt",
                json!({"path": "/home/link/a/b.txt"}),
                "Edit b.txt",
            ),
            // One elsewhere needs its path.
            (
                "Edit hosts",
                json!({"path": "/etc/hosts"}),
                "Edit hosts: /etc/hosts",
            ),
            // Flattened to a harmless line.
            (
                "echo hi # rm -rf x",
                json!({"command": "echo hi #\nrm -rf x"}),
                "echo hi # rm -rf x: echo hi # ⏎ rm -rf x",
            ),
            (
                "Run npm test",
                json!({"command": ["/bin/zsh", "-lc", "npm test"]}),
                "Run npm test",
            ),
            // The folder it runs in, though its name stands in the command.
            (
                "cp a /tmp && rm -rf *",
                json!({"command": "cp a /tmp && rm -rf *", "workdir": "/tmp"}),
                "cp a /tmp && rm -rf * (folder: /tmp)",
            ),
            (
                "Edit /a/b.txt",
                json!({"path": "/a/b.txt"}),
                "Edit /a/b.txt",
            ),
            ("Think", json!({}), "Think"),
            // A word that only holds it.
            ("bash", json!({"command": "sh"}), "bash: sh"),
            (
                "rm -rf /a/b",
                json!({"command": "rm -rf /a"}),
                "rm -rf /a/b: rm -rf /a",
            ),
            // Where it runs, if not in the chat's folder, and what it reaches.
            ("Run ls", json!({"command": "ls", "cwd": HOME}), "Run ls"),
            (
                "bash",
                json!({"command": "rm -rf *", "workdir": "/home/me"}),
                "bash: rm -rf * (folder: /home/me)",
            ),
            (
                "cat /etc/a",
                json!({"command": "cat /etc/a", "directories": ["/etc"]}),
                "cat /etc/a (folder: /etc)",
            ),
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
        // One name for two files says neither.
        let call = json!({"title": "Edit index.ts",
            "content": [diff("/a/index.ts"), diff("/b/index.ts")]});
        let wanted = "Edit index.ts: /a/index.ts, /b/index.ts";
        assert_eq!(title(&Asked::default(), call), wanted);
    }

    #[test]
    fn kiros_name_for_the_file_is_taken_when_nothing_else_says_it() {
        let mut params = asks(json!({"toolCallId": "c1", "title": "Write File"}));
        params["_meta"] = json!({"kiro": {"consent": {"resource": "probe.txt"}}});
        Asked::default().complete(&mut params, &home());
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
        let whole = format!("echo {}; rm -rf x", "x".repeat(MAX_CHARS - 15));
        assert_eq!(of(&whole), format!("bash: {whole}"));
        // What it does at its end shows, however long it is.
        let long = of(&format!("echo {}; rm -rf x", "x".repeat(MAX_CHARS - 8)));
        assert!(long.starts_with("bash: echo xxx"), "{long}");
        assert!(
            long.contains("x … (7 characters here are not shown) … x"),
            "{long}"
        );
        assert!(long.ends_with("x; rm -rf x"), "{long}");
        // pi's question is all that comes of it.
        let asked = json!({"title": format!("Allow bash? echo {}; rm -rf x", "x".repeat(4985))});
        let long = title(&Asked::default(), asked);
        assert!(long.starts_with("Allow bash? echo xxx"), "{long}");
        assert!(
            long.contains("(1012 characters here are not shown)"),
            "{long}"
        );
        assert!(long.ends_with("x; rm -rf x"), "{long}");
        // The title may be the command itself.
        for (says, wanted) in [
            ("echo hi\nrm -rf x", "echo hi ⏎ rm -rf x"),
            ("echo \u{2060}x\u{2028}y", "echo \\u{2060}x ⏎ y"),
        ] {
            let call = json!({"title": says, "rawInput": {"command": says}});
            assert_eq!(title(&Asked::default(), call), wanted);
        }
        // On version 2 the agent has a question of its own.
        let mut params = asks(json!({"title": "x".repeat(MAX_CHARS + 1)}));
        params[wire::V2_TITLE] = json!("Run it\nnow?");
        Asked::default().complete(&mut params, &home());
        assert_eq!(params[wire::V2_TITLE], "Run it ⏎ now?");
        let title = params["toolCall"]["title"].as_str().unwrap();
        assert!(
            title.contains("(1 characters here are not shown)"),
            "{title}"
        );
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
