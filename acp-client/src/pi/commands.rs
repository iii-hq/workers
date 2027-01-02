//! The adapter's own slash commands aren't in pi's get_commands.
//! Send them to the corresponding RPC methods, never to the model.

use serde_json::{Value, json};

use super::bridge::{Bridge, Pending};

const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "compact",
        "Compact the conversation",
        "optional instructions",
    ),
    (
        "autocompact",
        "Set automatic compaction",
        "on, off or toggle",
    ),
    (
        "session",
        "Show messages, tokens, cost and session file",
        "",
    ),
    ("name", "Name the session", "name"),
    ("export", "Export this conversation to HTML", ""),
    (
        "steering",
        "Show or set how pi delivers steers",
        "all or one-at-a-time",
    ),
    (
        "follow-up",
        "Show or set how pi delivers follow-ups",
        "all or one-at-a-time",
    ),
    ("changelog", "Show pi's version and release notes link", ""),
];

pub(super) fn list(data: &Value) -> Vec<Value> {
    let mut commands: Vec<_> = COMMANDS
        .iter()
        .map(|(name, description, hint)| {
            let mut item = json!({"name":name,"description":description});
            if !hint.is_empty() {
                item["input"] = json!({"type":"text","hint":hint});
            }
            item
        })
        .collect();
    for command in data["commands"].as_array().into_iter().flatten() {
        if let Some(name) = command["name"].as_str()
            && !commands.iter().any(|c| c["name"] == name)
        {
            commands.push(json!({"name":name, "description":command["description"]}));
        }
    }
    commands
}

pub(super) enum Reply {
    Stats,
    Export,
    Toggle,
    Mode(&'static str),
    Text(String),
}

pub(super) fn local(message: &str, version: &str) -> Option<(Value, Reply)> {
    let command = message.trim().strip_prefix('/')?;
    let (name, args) = command
        .split_once(char::is_whitespace)
        .unwrap_or((command, ""));
    let args = args.trim();
    let state = json!({"type":"get_state"});
    Some(match name {
        "session" => (json!({"type":"get_session_stats"}), Reply::Stats),
        "export" => (json!({"type":"export_html"}), Reply::Export),
        "name" if args.is_empty() => (state, Reply::Text("Usage: /name <name>".into())),
        "name" => (
            json!({"type":"set_session_name", "name":args}),
            Reply::Text(format!("Session named {args}.")),
        ),
        "autocompact" => match args {
            "" | "toggle" => (state, Reply::Toggle),
            "on" | "true" | "enable" | "enabled" => auto(true),
            "off" | "false" | "disable" | "disabled" => auto(false),
            _ => (
                state,
                Reply::Text("Usage: /autocompact on, off or toggle".into()),
            ),
        },
        "steering" | "follow-up" => {
            let (method, key) = if name == "steering" {
                ("set_steering_mode", "steeringMode")
            } else {
                ("set_follow_up_mode", "followUpMode")
            };
            match args {
                "" => (state, Reply::Mode(key)),
                "all" | "one-at-a-time" => (
                    json!({"type":method,"mode":args}),
                    Reply::Text(format!("{name}: {args}")),
                ),
                _ => (
                    state,
                    Reply::Text(format!("Usage: /{name} all or one-at-a-time")),
                ),
            }
        }
        "changelog" => (
            state,
            Reply::Text(format!(
                "pi {version} release notes: https://github.com/earendil-works/pi/blob/main/packages/coding-agent/CHANGELOG.md"
            )),
        ),
        _ => return None,
    })
}

fn auto(enabled: bool) -> (Value, Reply) {
    let text = if enabled { "on" } else { "off" };
    (
        json!({"type":"set_auto_compaction","enabled":enabled}),
        Reply::Text(format!("Automatic compaction is {text}.")),
    )
}

fn stats(data: &Value) -> String {
    let fields = [
        ("/sessionId", "Session"),
        ("/sessionFile", "File"),
        ("/totalMessages", "Messages"),
        ("/tokens/input", "Input tokens"),
        ("/tokens/output", "Output tokens"),
        ("/tokens/cacheRead", "Tokens read from cache"),
        ("/tokens/cacheWrite", "Tokens written to cache"),
        ("/tokens/total", "Total tokens"),
        ("/cost", "Cost in USD"),
    ];
    fields
        .into_iter()
        .filter_map(|(path, label)| {
            let value = data.pointer(path)?;
            match value {
                Value::String(s) => Some(format!("{label}: {s}")),
                Value::Number(n) => Some(format!("{label}: {n}")),
                _ => None,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Bridge {
    pub(super) async fn local_reply(&mut self, id: Value, reply: Reply, event: &Value) {
        if event["success"] != true {
            return self.accepted(id, true, false, event).await;
        }
        let data = &event["data"];
        let text = match reply {
            Reply::Stats => stats(data),
            Reply::Export => format!(
                "Session exported to {}",
                data["path"].as_str().unwrap_or("HTML")
            ),
            Reply::Mode(key) => format!("Delivery: {}", data[key].as_str().unwrap_or("unknown")),
            Reply::Text(text) => text,
            Reply::Toggle => {
                if let Some(enabled) = data["autoCompactionEnabled"].as_bool() {
                    let (call, reply) = auto(!enabled);
                    return self.request(call, Pending::Local(id, reply));
                }
                "pi did not report whether automatic compaction is on.".into()
            }
        };
        self.accepted(
            id,
            true,
            false,
            &json!({"success":true,"data":{"disposition":"handled"}}),
        )
        .await;
        self.update(
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}),
        )
        .await;
    }
}
