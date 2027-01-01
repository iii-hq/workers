//! Codex's slash commands. The app server has none: they belong to its
//! terminal, and to the ACP adapter, whose names and meaning these have.

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Compact,
    /// What to review, as `review/start` takes it.
    Review(Value),
    /// Turns plan mode on, for this message when there is one, or the mode
    /// round when there is none.
    Plan(Option<String>),
    Status,
    Skills,
    Mcp,
    Rename(String),
    /// Only says something.
    Say(String),
}

/// The name, what it does, and what may follow it.
const LISTED: [(&str, &str, Option<&str>); 9] = [
    (
        "compact",
        "Summarize the conversation, so that it takes less room",
        None,
    ),
    (
        "review",
        "Review the uncommitted changes, or what you say",
        Some("what to review"),
    ),
    (
        "review-branch",
        "Review the changes against a branch",
        Some("branch name"),
    ),
    ("review-commit", "Review a commit", Some("commit hash")),
    (
        "plan",
        "Plan before anything is changed; once more turns it off",
        Some("what to plan"),
    ),
    ("status", "Show what this conversation runs with", None),
    ("skills", "List Codex's skills", None),
    ("mcp", "List Codex's MCP servers", None),
    (
        "rename",
        "Give the conversation another name",
        Some("new name"),
    ),
];

/// The adapter's commands that aren't here.
const ELSEWHERE: [(&str, &str); 2] = [
    (
        "goal",
        "/goal isn't there while Codex runs without its adapter.",
    ),
    ("logout", "Sign Codex out in Settings › Harnesses."),
];

/// The list for the chat's `/` menu.
pub fn listed() -> Value {
    let commands = LISTED.map(|(name, description, hint)| {
        let input = hint.map(|hint| json!({ "hint": hint }));
        json!({"name": name, "description": description, "input": input})
    });
    json!({"sessionUpdate": "available_commands_update", "availableCommands": commands})
}

/// The command a message is; `None` for one to Codex itself, which can begin
/// with a slash too.
pub fn parse(prompt: &Value) -> Option<Command> {
    let blocks = prompt.as_array()?;
    let text = blocks.first()?["text"].as_str()?.trim();
    let line = text.strip_prefix('/')?;
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let (name, rest) = (name.to_lowercase(), rest.trim());
    let name = name.as_str();
    let known = LISTED.iter().find(|(known, ..)| *known == name);
    if let Some((_, instead)) = ELSEWHERE.iter().find(|(known, _)| *known == name) {
        return Some(Command::Say(instead.to_string()));
    }
    let (_, _, hint) = known?;
    let say = |says: String| Some(Command::Say(says));
    if blocks.len() > 1 && (name != "plan" || rest.is_empty()) {
        return say(format!("/{name} takes no files. Send it alone."));
    }
    if hint.is_none() && !rest.is_empty() {
        return say(format!("/{name} takes nothing after it."));
    }
    let given = (!rest.is_empty()).then(|| rest.to_string());
    let needs = || {
        let hint = hint.unwrap_or_default();
        Command::Say(format!("Say which one: /{name} <{hint}>"))
    };
    Some(match (name, given) {
        ("compact", _) => Command::Compact,
        ("review", None) => Command::Review(json!({"type": "uncommittedChanges"})),
        ("review", Some(what)) => Command::Review(json!({"type": "custom", "instructions": what})),
        ("review-branch", Some(branch)) => {
            Command::Review(json!({"type": "baseBranch", "branch": branch}))
        }
        ("review-commit", Some(sha)) => {
            Command::Review(json!({"type": "commit", "sha": sha, "title": null}))
        }
        ("plan", given) => Command::Plan(given),
        ("status", _) => Command::Status,
        ("skills", _) => Command::Skills,
        ("mcp", _) => Command::Mcp,
        ("rename", Some(name)) => Command::Rename(name),
        _ => needs(),
    })
}

/// What the conversation runs with, by its session's options.
pub fn status(options: &Value, plans: bool, folder: &str, thread: &str) -> String {
    let options = options.as_array().into_iter().flatten();
    let mut lines: Vec<String> = options
        .filter_map(|option| {
            let now = &option["currentValue"];
            let rows = option["options"].as_array()?;
            let row = rows.iter().find(|row| row["value"] == *now);
            let name = row.map_or(now, |row| &row["name"]).as_str()?;
            Some(format!("- {}: {name}", option["name"].as_str()?))
        })
        .collect();
    if plans {
        lines.push("- Plan mode: on".into());
    }
    lines.push(format!("- Folder: `{folder}`"));
    lines.push(format!("- Codex's session: `{thread}`"));
    lines.join("\n")
}

/// The folder's list includes skills switched off only for this thread.
pub fn skills(answer: &Value, off: Option<&Value>) -> String {
    let rules = off.and_then(Value::as_array).into_iter().flatten();

    let folders = answer["data"].as_array().into_iter().flatten();
    let skills = folders.filter_map(|folder| folder["skills"].as_array());
    let on = skills.flatten().filter(|skill| skill["enabled"] != false);
    let lines: Vec<String> = on
        .filter_map(|skill| {
            let hidden = rules.clone().any(|rule| {
                rule.get("name").is_some_and(|name| name == &skill["name"])
                    || rule.get("path").is_some_and(|path| path == &skill["path"])
            });
            if hidden {
                return None;
            }
            let short = [&skill["shortDescription"], &skill["description"]];
            let about = short.into_iter().find_map(Value::as_str);
            Some(row(skill["name"].as_str()?, about.unwrap_or_default()))
        })
        .collect();
    match lines.is_empty() {
        true => "Codex has no skills here.".into(),
        false => lines.join("\n"),
    }
}

pub fn servers(rows: &[Value]) -> String {
    let lines: Vec<String> = rows
        .iter()
        .filter_map(|server| {
            let tools = server["tools"].as_object().map_or(0, |tools| tools.len());
            let about = match (server["toolsError"].as_str(), &server["authStatus"]) {
                (_, signed) if *signed == "notLoggedIn" => "not signed in".to_string(),
                (Some(error), _) => format!("doesn't work: {error}"),
                _ if tools == 1 => "1 tool".to_string(),
                _ => format!("{tools} tools"),
            };
            Some(row(server["name"].as_str()?, &about))
        })
        .collect();
    match lines.is_empty() {
        true => "Codex has no MCP servers.".into(),
        false => lines.join("\n"),
    }
}

fn row(name: &str, about: &str) -> String {
    let about = about.lines().next().unwrap_or_default().trim();
    match about.is_empty() {
        true => format!("- **{name}**"),
        false => format!("- **{name}**: {about}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Option<Command> {
        parse(&json!([{"type": "text", "text": text}]))
    }

    fn says(text: &str) -> String {
        match of(text) {
            Some(Command::Say(says)) => says,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn each_listed_command_is_known() {
        let listed = listed();
        for command in listed["availableCommands"].as_array().unwrap() {
            let name = command["name"].as_str().unwrap();
            assert!(of(&format!("/{name}")).is_some(), "{name}");
            let takes = command["input"]["hint"].is_string();
            assert_eq!(says_no_more(name), !takes, "{name}");
        }
    }

    fn says_no_more(name: &str) -> bool {
        matches!(of(&format!("/{name} more")), Some(Command::Say(_)))
    }

    #[test]
    fn what_follows_a_command_is_its_own() {
        let review = |target| Some(Command::Review(target));
        assert_eq!(of("/review"), review(json!({"type": "uncommittedChanges"})));
        assert_eq!(
            of("  /review only the\ntests "),
            review(json!({"type": "custom", "instructions": "only the\ntests"}))
        );
        assert_eq!(
            of("/review-branch main"),
            review(json!({"type": "baseBranch", "branch": "main"}))
        );
        assert_eq!(of("/Plan"), Some(Command::Plan(None)));
        assert_eq!(
            of("/plan the move"),
            Some(Command::Plan(Some("the move".into())))
        );
        assert!(says("/review-branch").contains("branch name"));
        assert!(says("/rename").contains("new name"));
        assert!(says("/logout").contains("Settings"));
        assert!(says("/goal win").contains("/goal"));
    }

    /// Prevents: a message that never reaches Codex, because it begins like a
    /// command.
    #[test]
    fn a_message_that_only_begins_with_a_slash_is_codexs() {
        for text in [
            "/tmp/log is full",
            "/reviews are late",
            "/ review",
            "/",
            "review",
            "",
        ] {
            assert_eq!(of(text), None, "{text}");
        }
        assert_eq!(parse(&json!([{"type": "image", "data": "QQ=="}])), None);
        assert_eq!(parse(&Value::Null), None);
        let with_a_file = |text: &str| {
            parse(&json!([{"type": "text", "text": text}, {"type": "image", "data": "QQ=="}]))
        };
        assert!(matches!(with_a_file("/compact"), Some(Command::Say(_))));
        assert!(matches!(with_a_file("/plan"), Some(Command::Say(_))));
        assert!(matches!(with_a_file("/plan it"), Some(Command::Plan(_))));
    }

    #[test]
    fn the_list_leaves_out_skills_and_copies_switched_off_for_the_thread() {
        let answer = json!({"data": [{"skills": [
            {"name": "deploy", "enabled": true},
            {"name": "review", "path": "/own", "description": "Mine.", "enabled": true},
            {"name": "review", "path": "/copy", "description": "Other.", "enabled": true}
        ]}]});
        let off =
            json!([{"name": "deploy", "enabled": false}, {"path": "/copy", "enabled": false}]);
        assert_eq!(skills(&answer, Some(&off)), "- **review**: Mine.");
    }

    #[test]
    fn the_lists_are_short_lines() {
        let answer = json!({"data": [{"cwd": "/w", "skills": [
            {"name": "deploy", "description": "Deploys.\nIn detail", "enabled": true},
            {"name": "off", "description": "x", "enabled": false},
        ]}]});
        assert_eq!(skills(&answer, None), "- **deploy**: Deploys.");
        assert_eq!(skills(&Value::Null, None), "Codex has no skills here.");
        let rows = [
            json!({"name": "docs", "tools": {"find": {}}, "authStatus": "unsupported"}),
            json!({"name": "mail", "tools": {}, "authStatus": "notLoggedIn"}),
            json!({"name": "odd", "tools": {}, "toolsError": "no such file"}),
        ];
        assert_eq!(
            servers(&rows),
            "- **docs**: 1 tool\n- **mail**: not signed in\n- **odd**: doesn't work: no such file"
        );
        let options = json!([{"name": "Model", "currentValue": "big",
            "options": [{"value": "big", "name": "Big"}]}]);
        assert_eq!(
            status(&options, true, "/w", "t"),
            "- Model: Big\n- Plan mode: on\n- Folder: `/w`\n- Codex's session: `t`"
        );
    }
}
