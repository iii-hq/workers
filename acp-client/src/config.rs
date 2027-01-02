//! The `acp-client` configuration entry: the agents it launches, the
//! timeouts, whether agents are told about the iii command line tool, and
//! whether every permission request is allowed. A wrong agent entry is
//! reported as an [`Issue`] and skipped; the others load. So is an entry
//! that runs Claude Code's ACP adapter: Claude Code is the `claude-code`
//! Chat harness of the provider-claude-code worker, never an ACP agent here.

use crate::builtin::{names_package, turns_on};
use crate::gateway::Gateway;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_IDLE_TIMEOUT_S: u64 = 600;
pub const DEFAULT_TURN_IDLE_TIMEOUT_S: u64 = 900;
/// Seven days. Later code adds these timeouts to an `Instant`, which panics
/// on overflow, so a huge value must never get through.
pub const MAX_TIMEOUT_S: u64 = 7 * 24 * 3600;
pub const MAX_NAME_CHARS: usize = 48;
/// `acp-client` is the worker's own namespace.
pub const RESERVED_KEYS: [&str; 1] = ["client"];

/// Claude Code's ACP adapter, by its package and executable names, the
/// earlier ones included. An entry that runs it is refused under any key.
pub const CLAUDE_CODE_ADAPTER: [&str; 4] = [
    "@agentclientprotocol/claude-agent-acp",
    "claude-agent-acp",
    "@zed-industries/claude-code-acp",
    "claude-code-acp",
];

/// A variable only Claude Code's ACP adapter reads: an entry whose `env`
/// sets it runs the adapter, whatever its command.
pub const CLAUDE_CODE_ADAPTER_ENV: &str = "CLAUDE_CODE_EXECUTABLE";

pub(crate) const HARNESS_PREFIX: &str = "acp-";
/// Copied from `harness/src/functions/harnesses.rs` (`MAX_ID_LEN`): the
/// longest harness id session-manager accepts.
const MAX_HARNESS_ID_LEN: usize = 64;

/// The entry's value as stored. Anything that is not an object reads as empty.
#[derive(Debug, Clone, PartialEq)]
pub struct RawConfig(pub Map<String, Value>);

impl RawConfig {
    pub fn from_value(value: &Value) -> RawConfig {
        RawConfig(value.as_object().cloned().unwrap_or_default())
    }
}

/// One agent CLI, under the key that names its harness `acp-<key>`.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentEntry {
    pub key: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub mode: Option<String>,
    pub cwd: Option<PathBuf>,
    pub disabled: bool,
    /// Made from a row of the table of known agent CLIs, not written by the person.
    pub builtin: bool,
    /// The ACP version wanted: its row's for a built-in, else 1. Not in the
    /// fingerprint, so a conversation started on the other version resumes.
    pub protocol: u8,
}

impl AgentEntry {
    pub fn harness_id(&self) -> String {
        format!("{HARNESS_PREFIX}{}", self.key)
    }

    /// Covers only what changes the process a probe starts, so a new name,
    /// mode or folder keeps the cached probe.
    pub fn fingerprint(&self) -> String {
        let launch = json!({ "command": self.command, "args": self.args, "env": self.env });
        format!("{:x}", Sha256::digest(launch.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Issue {
    /// Dotted path into the entry's value, such as `agents.opencode.name`.
    pub path: String,
    pub message: String,
}

/// What the worker allows with no card. Ordered: a stricter level is smaller,
/// and `Chat`, which is one of the others per chat, is above `Off` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AutoAllow {
    /// As `Off`, because the setting is mistyped or could not be read again.
    /// The chat's permission mode still sets the agent's own: `Off` alone
    /// would leave the agent in a mode that sends no request.
    Unread,
    /// Every permission request shows a card.
    Off,
    /// As the chat's permission mode says: `All` in a chat on `full`,
    /// else none. `Manager::level_now` reads it.
    Chat,
    /// Reads, and file changes inside the chat's folder; the rest shows a card.
    Edits,
    /// Every approval; what only the person answers shows a card.
    All,
}

impl AutoAllow {
    /// `true`, `"edits"`, `"chat"` or `false`: the settings' own spelling.
    pub fn to_json(self) -> Value {
        match self {
            AutoAllow::All => json!(true),
            AutoAllow::Edits => json!("edits"),
            AutoAllow::Chat => json!("chat"),
            AutoAllow::Off | AutoAllow::Unread => json!(false),
        }
    }

    /// The chat's permission mode sets the mode of an agent that has Codex's.
    pub(crate) fn chat_sets_mode(self) -> bool {
        matches!(self, AutoAllow::Chat | AutoAllow::Unread)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Disabled entries included.
    pub agents: BTreeMap<String, AgentEntry>,
    pub idle_timeout: Duration,
    pub turn_idle_timeout: Duration,
    /// Agents get `III_URL` and a note on how to call iii functions with `iii call`.
    pub iii_cli: bool,
    /// What a permission request gets with no card.
    pub auto_allow: AutoAllow,
    /// The agent PATH gets the folders the person's login shell adds.
    pub login_shell_path: bool,
    /// Installed agent CLIs of the built-in table become agents.
    pub auto_detect: bool,
    /// An agent that wants ACP v2 is offered it; off, every agent speaks v1.
    pub protocol_v2: bool,
    /// The built-in Codex runs through its own app server, not its adapter.
    pub codex_app_server: bool,
    /// Run the built-in pi through its own RPC, including the probe.
    pub pi_rpc: bool,
    /// Use OpenCode 2's server for turns.
    pub opencode_server: bool,
    /// Its models are offered in the agents that take an address of their own.
    pub gateway: Option<Gateway>,
    pub issues: Vec<Issue>,
}

fn issue(path: impl Into<String>, message: impl Into<String>) -> Issue {
    Issue {
        path: path.into(),
        message: message.into(),
    }
}

/// A value the form left unset reads as absent.
fn present<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    o.get(key).filter(|v| !v.is_null())
}

pub fn parse(raw: &RawConfig) -> Settings {
    let mut issues = Vec::new();
    let mut agents = BTreeMap::new();
    match present(&raw.0, "agents") {
        None => {}
        Some(Value::Object(entries)) => {
            // `{"disabled": false}` alone turns a built-in on that is off by itself.
            let written = entries.iter().filter(|(key, value)| !turns_on(key, value));
            for (key, value) in written {
                match check_agent(key, value) {
                    Ok(entry) => {
                        agents.insert(key.clone(), entry);
                    }
                    Err(found) => issues.extend(found),
                }
            }
        }
        Some(_) => issues.push(issue(
            "agents",
            "Agents must be a map from an agent id to its settings.",
        )),
    }
    let idle_timeout = timeout(raw, "idle_timeout_s", DEFAULT_IDLE_TIMEOUT_S, &mut issues);
    let turn_idle_timeout = timeout(
        raw,
        "turn_idle_timeout_s",
        DEFAULT_TURN_IDLE_TIMEOUT_S,
        &mut issues,
    );
    let iii_cli = match present(&raw.0, "iii_cli") {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            issues.push(issue(
                "iii_cli",
                "Tell agents about the iii command line tool must be true or false.",
            ));
            true
        }
    };
    // A mistyped value must not allow anything, in a chat on `full` either.
    let auto_allow = match present(&raw.0, "auto_allow") {
        None => AutoAllow::Chat,
        Some(Value::Bool(true)) => AutoAllow::All,
        Some(Value::Bool(false)) => AutoAllow::Off,
        Some(Value::String(level)) if level == "edits" => AutoAllow::Edits,
        Some(Value::String(level)) if level == "chat" => AutoAllow::Chat,
        Some(_) => {
            issues.push(issue(
                "auto_allow",
                "Permission requests must be true, false, \"edits\" or \"chat\".",
            ));
            AutoAllow::Unread
        }
    };
    // Off when mistyped: it runs the person's shell and its startup files.
    let login_shell_path = match present(&raw.0, "login_shell_path") {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            issues.push(issue(
                "login_shell_path",
                "Read PATH from the login shell must be true or false.",
            ));
            false
        }
    };
    // Off when mistyped: it starts the agent CLIs it finds.
    let auto_detect = match present(&raw.0, "auto_detect") {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            issues.push(issue(
                "auto_detect",
                "Find installed agent CLIs must be true or false.",
            ));
            false
        }
    };
    let protocol_v2 = match present(&raw.0, "protocol_v2") {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            issues.push(issue(
                "protocol_v2",
                "Speak ACP v2 with the agents that know it must be true or false.",
            ));
            true
        }
    };
    // Off when mistyped, as when it is missing.
    let codex_app_server = match present(&raw.0, "codex_app_server") {
        None => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            issues.push(issue(
                "codex_app_server",
                "Talk to Codex without its adapter must be true or false.",
            ));
            false
        }
    };
    let pi_rpc = match present(&raw.0, "pi_rpc") {
        None => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            issues.push(issue(
                "pi_rpc",
                "Talk to pi without its adapter must be true or false.",
            ));
            false
        }
    };
    let opencode_server = match present(&raw.0, "opencode_server") {
        None => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            issues.push(issue(
                "opencode_server",
                "Use OpenCode's server must be true or false.",
            ));
            false
        }
    };
    let gateway = match present(&raw.0, "gateway").map(check_gateway) {
        None => None,
        Some(Ok(gateway)) => Some(gateway),
        Some(Err(found)) => {
            issues.push(found);
            None
        }
    };
    Settings {
        agents,
        gateway,
        opencode_server,
        idle_timeout,
        turn_idle_timeout,
        iii_cli,
        auto_allow,
        login_shell_path,
        auto_detect,
        protocol_v2,
        codex_app_server,
        pi_rpc,
        issues,
    }
}

fn check_gateway(value: &Value) -> Result<Gateway, Issue> {
    let text = |key: &str| value[key].as_str().map(str::trim).unwrap_or_default();
    let url = text("url").trim_end_matches('/');
    let url = url.strip_suffix("/v1").unwrap_or(url);
    let parsed = reqwest::Url::parse(url).ok();
    let plain = parsed.filter(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    });
    if plain.is_none() {
        return Err(issue(
            "gateway.url",
            "The gateway's address must start with http:// or https:// and have no key in it.",
        ));
    }
    let key_env = text("key_env");
    let named = !key_env.is_empty()
        && !key_env.starts_with(|c: char| c.is_ascii_digit())
        && key_env
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !named {
        return Err(issue(
            "gateway.key_env",
            "Name the variable of the worker's environment that has the gateway's key, not the key itself.",
        ));
    }
    Ok(Gateway {
        url: url.to_string(),
        key_env: key_env.to_string(),
    })
}

fn timeout(raw: &RawConfig, key: &str, default: u64, issues: &mut Vec<Issue>) -> Duration {
    let secs = match present(&raw.0, key) {
        None => default,
        Some(v) => v
            .as_u64()
            .filter(|s| (1..=MAX_TIMEOUT_S).contains(s))
            .unwrap_or_else(|| {
                issues.push(issue(
                    key,
                    format!(
                        "Must be a whole number of seconds from 1 to {MAX_TIMEOUT_S} (seven days). Using the default, {default}."
                    ),
                ));
                default
            }),
    };
    Duration::from_secs(secs)
}

/// Copied from `harness/src/functions/harnesses.rs` (`is_harness_id`).
fn is_harness_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_HARNESS_ID_LEN
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Checks one entry of `agents`. A bad key is the only issue reported for
/// its entry; otherwise every bad field is.
pub fn check_agent(key: &str, raw: &Value) -> Result<AgentEntry, Vec<Issue>> {
    let at = |field: &str| format!("agents.{key}.{field}");
    if !key.starts_with(|c: char| c.is_ascii_lowercase())
        || !is_harness_id(&format!("{HARNESS_PREFIX}{key}"))
    {
        let max = MAX_HARNESS_ID_LEN - HARNESS_PREFIX.len();
        return Err(vec![issue(
            format!("agents.{key}"),
            format!(
                "The agent id `{key}` must start with a lowercase letter and use only lowercase letters, digits and dashes, at most {max} characters."
            ),
        )]);
    }
    if RESERVED_KEYS.contains(&key) {
        return Err(vec![issue(
            format!("agents.{key}"),
            format!(
                "The agent id `{key}` is reserved: its harness would be `{HARNESS_PREFIX}{key}`, the name of this worker. Choose another id."
            ),
        )]);
    }
    let Some(o) = raw.as_object() else {
        return Err(vec![issue(
            format!("agents.{key}"),
            "An agent must be an object with at least a `command`.",
        )]);
    };
    if let Some(how) = claude_code_adapter(o) {
        return Err(vec![issue(
            format!("agents.{key}"),
            format!(
                "The agent `{key}` runs Claude Code's ACP adapter ({how}), which acp-client does not start. Claude Code runs as the `claude-code` Chat harness, from the provider-claude-code worker."
            ),
        )]);
    }
    let mut issues = Vec::new();

    let name = match optional_text(o, "name") {
        Ok(None) => key.to_string(),
        Ok(Some(n)) if n.chars().count() <= MAX_NAME_CHARS => n,
        _ => {
            issues.push(issue(
                at("name"),
                format!("The name must be text of at most {MAX_NAME_CHARS} characters."),
            ));
            String::new()
        }
    };

    let disabled = match present(o, "disabled") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            issues.push(issue(at("disabled"), "Disabled must be true or false."));
            false
        }
    };

    // `{"disabled": true}` alone turns a built-in off.
    let command = match present(o, "command") {
        Some(Value::String(c)) if is_command(c) => c.clone(),
        None if disabled => String::new(),
        Some(Value::String(c)) if disabled && c.trim().is_empty() => String::new(),
        _ => {
            issues.push(issue(
                at("command"),
                "The command must be a program on the worker's PATH, such as `opencode`, or an absolute path.",
            ));
            String::new()
        }
    };

    let args = match present(o, "args") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .and_then(|a| a.iter().map(|s| s.as_str().map(String::from)).collect())
            .unwrap_or_else(|| {
                issues.push(issue(
                    at("args"),
                    "The arguments must be a list of text values.",
                ));
                Vec::new()
            }),
    };

    let mut env = BTreeMap::new();
    match present(o, "env") {
        None => {}
        Some(Value::Object(vars)) => {
            for (name, value) in vars {
                match value.as_str() {
                    Some(v) => {
                        env.insert(name.clone(), v.to_string());
                    }
                    None => issues.push(issue(
                        at(&format!("env.{name}")),
                        format!("The value of `{name}` must be text."),
                    )),
                }
            }
        }
        Some(_) => issues.push(issue(
            at("env"),
            "The environment must be a map from a variable name to its text value.",
        )),
    }

    let mode = optional_text(o, "mode").unwrap_or_else(|()| {
        issues.push(issue(
            at("mode"),
            "The mode must be text: the id of one of the agent's own modes.",
        ));
        None
    });

    let cwd = match optional_text(o, "cwd") {
        Ok(None) => None,
        Ok(Some(dir)) if Path::new(&dir).is_absolute() => Some(PathBuf::from(dir)),
        _ => {
            issues.push(issue(
                at("cwd"),
                "The working folder must be an absolute path.",
            ));
            None
        }
    };

    if !issues.is_empty() {
        return Err(issues);
    }
    Ok(AgentEntry {
        key: key.to_string(),
        name,
        command,
        args,
        env,
        mode,
        cwd,
        disabled,
        builtin: false,
        protocol: wanted_protocol(o),
    })
}

/// A person's entry speaks ACP v1; the tests' fake agent may ask for v2.
#[cfg(feature = "test-fixtures")]
fn wanted_protocol(o: &Map<String, Value>) -> u8 {
    match o.get("protocol").and_then(Value::as_u64) {
        Some(2) => 2,
        _ => 1,
    }
}

#[cfg(not(feature = "test-fixtures"))]
fn wanted_protocol(_: &Map<String, Value>) -> u8 {
    1
}

/// How the raw entry `o`, enabled or not, runs Claude Code's ACP adapter, if
/// it does: its `command` or one of its `args` names the adapter's package
/// or executable ([`CLAUDE_CODE_ADAPTER`]) with or without a version or a
/// folder, after an `=` (`--package=`) or as an `npm:` alias, whatever runs
/// it (`npx`, `npm exec`, `bunx`, `node`, …); or its `env` sets
/// [`CLAUDE_CODE_ADAPTER_ENV`]. Values of the wrong type are skipped here.
fn claude_code_adapter(o: &Map<String, Value>) -> Option<String> {
    let command = o.get("command").and_then(Value::as_str);
    let args = o
        .get("args")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let words: Vec<&str> = command
        .into_iter()
        .chain(args.filter_map(Value::as_str))
        .collect();
    if let Some(name) = CLAUDE_CODE_ADAPTER
        .iter()
        .find(|n| words.iter().any(|w| names_package(w, n)))
    {
        return Some(format!("`{name}`"));
    }
    let env = o.get("env").and_then(Value::as_object);
    env.is_some_and(|e| e.contains_key(CLAUDE_CODE_ADAPTER_ENV))
        .then(|| format!("`{CLAUDE_CODE_ADAPTER_ENV}` in its `env`"))
}

/// Text that may be unset. A blank string is unset too: the form sends one
/// for a field left empty.
fn optional_text(o: &Map<String, Value>, key: &str) -> Result<Option<String>, ()> {
    match present(o, key) {
        None => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(()),
    }
}

/// A bare program name, looked up on `PATH`, or an absolute path; a relative
/// path would depend on the worker's own folder.
fn is_command(c: &str) -> bool {
    !c.trim().is_empty() && (Path::new(c).is_absolute() || !c.contains(['/', '\\']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(value: Value) -> Settings {
        parse(&RawConfig::from_value(&value))
    }

    fn issue_paths(issues: &[Issue]) -> Vec<&str> {
        issues.iter().map(|i| i.path.as_str()).collect()
    }

    fn entry_issues(key: &str, raw: Value) -> Vec<Issue> {
        check_agent(key, &raw).expect_err(&format!("{key}: {raw}"))
    }

    #[test]
    fn the_design_example_loads_two_agents_and_the_default_timeouts() {
        let s = settings(json!({
            "agents": {
                "antigravity": { "name": "Antigravity", "command": "agy", "args": ["acp"], "env": {}, "mode": "auto" },
                "opencode":    { "name": "OpenCode",    "command": "opencode", "args": ["acp"] }
            },
            "idle_timeout_s": 600,
            "turn_idle_timeout_s": 900
        }));
        assert_eq!(s.issues, vec![]);
        assert_eq!(s.agents.len(), 2);
        let agy = &s.agents["antigravity"];
        assert_eq!(agy.key, "antigravity");
        assert_eq!(agy.name, "Antigravity");
        assert_eq!(agy.command, "agy");
        assert_eq!(agy.args, vec!["acp".to_string()]);
        assert_eq!(agy.mode.as_deref(), Some("auto"));
        assert!(agy.env.is_empty());
        assert!(!agy.disabled);
        assert_eq!(s.agents["opencode"].mode, None);
        assert_eq!(s.idle_timeout, Duration::from_secs(600));
        assert_eq!(s.turn_idle_timeout, Duration::from_secs(900));

        let empty = settings(json!({}));
        assert!(empty.agents.is_empty());
        assert_eq!(empty.issues, vec![]);
        assert_eq!(
            empty.idle_timeout,
            Duration::from_secs(DEFAULT_IDLE_TIMEOUT_S)
        );
        assert_eq!(
            empty.turn_idle_timeout,
            Duration::from_secs(DEFAULT_TURN_IDLE_TIMEOUT_S)
        );
        assert!(RawConfig::from_value(&json!("x")).0.is_empty());
    }

    #[test]
    fn keys_must_be_lowercase_ids_whose_harness_id_fits_64() {
        for key in ["Bad", "1a", "a_b", "", "-a"] {
            let issues = entry_issues(key, json!({"command": "agy"}));
            assert_eq!(issue_paths(&issues), vec![format!("agents.{key}")], "{key}");
        }
        let ok = "a".repeat(60);
        assert!(check_agent(&ok, &json!({"command": "agy"})).is_ok());
        assert_eq!("acp-".len() + ok.len(), 64);
        let long = "a".repeat(61);
        assert_eq!(
            issue_paths(&entry_issues(&long, json!({"command": "agy"}))),
            vec![format!("agents.{long}")]
        );
        assert!(check_agent("my-agent2", &json!({"command": "agy"})).is_ok());
    }

    #[test]
    fn the_key_client_is_reserved_for_the_workers_own_namespace() {
        let issues = entry_issues("client", json!({"command": "agy"}));
        assert_eq!(issue_paths(&issues), vec!["agents.client"]);
        assert!(issues[0].message.contains("acp-client"), "{issues:?}");
    }

    #[test]
    fn an_invalid_entry_is_skipped_and_the_others_load() {
        let s = settings(json!({"agents": {
            "Bad": {"command": "agy"},
            "nocommand": {"name": "x"},
            "notobject": "agy",
            "good": {"command": "agy"}
        }}));
        assert_eq!(s.agents.keys().collect::<Vec<_>>(), vec!["good"]);
        assert_eq!(
            issue_paths(&s.issues),
            vec!["agents.Bad", "agents.nocommand.command", "agents.notobject"]
        );

        let s = settings(json!({"agents": ["x"]}));
        assert!(s.agents.is_empty());
        assert_eq!(issue_paths(&s.issues), vec!["agents"]);
    }

    #[test]
    fn name_defaults_to_the_key_and_is_at_most_48_chars() {
        let e = check_agent("opencode", &json!({"command": "opencode"})).unwrap();
        assert_eq!(e.name, "opencode");
        // The form sends an empty name for a new entry.
        let e = check_agent("opencode", &json!({"command": "opencode", "name": ""})).unwrap();
        assert_eq!(e.name, "opencode");
        let e = check_agent("k", &json!({"command": "agy", "name": "é".repeat(48)})).unwrap();
        assert_eq!(e.name.chars().count(), 48);
        let issues = entry_issues("k", json!({"command": "agy", "name": "x".repeat(49)}));
        assert_eq!(issue_paths(&issues), vec!["agents.k.name"]);
        let issues = entry_issues("k", json!({"command": "agy", "name": 5}));
        assert_eq!(issue_paths(&issues), vec!["agents.k.name"]);
    }

    #[test]
    fn command_is_a_bare_name_or_an_absolute_path() {
        for bad in [json!(""), json!("  "), json!("bin/agy"), json!(5)] {
            let issues = entry_issues("k", json!({ "command": bad }));
            assert_eq!(issue_paths(&issues), vec!["agents.k.command"], "{bad}");
        }
        assert_eq!(
            issue_paths(&entry_issues("k", json!({}))),
            vec!["agents.k.command"]
        );
        for good in ["agy", "/usr/bin/agy"] {
            let e = check_agent("k", &json!({ "command": good })).unwrap();
            assert_eq!(e.command, good);
        }
    }

    #[test]
    fn args_and_env_values_must_be_strings_and_cwd_absolute() {
        let cases = [
            (json!({"command": "agy", "args": "acp"}), "agents.k.args"),
            (
                json!({"command": "agy", "args": ["acp", 1]}),
                "agents.k.args",
            ),
            (json!({"command": "agy", "env": "A=1"}), "agents.k.env"),
            (json!({"command": "agy", "env": {"A": 1}}), "agents.k.env.A"),
            (json!({"command": "agy", "cwd": "rel/dir"}), "agents.k.cwd"),
            (json!({"command": "agy", "cwd": 5}), "agents.k.cwd"),
            (json!({"command": "agy", "mode": 5}), "agents.k.mode"),
            (
                json!({"command": "agy", "disabled": "yes"}),
                "agents.k.disabled",
            ),
        ];
        for (raw, path) in cases {
            assert_eq!(
                issue_paths(&entry_issues("k", raw.clone())),
                vec![path],
                "{raw}"
            );
        }
        let e = check_agent(
            "k",
            &json!({"command": "agy", "args": ["acp", "--x"], "env": {"B": "2", "A": "1"}, "cwd": "/work"}),
        )
        .unwrap();
        assert_eq!(e.args, vec!["acp".to_string(), "--x".to_string()]);
        assert_eq!(
            e.env,
            BTreeMap::from([("A".into(), "1".into()), ("B".into(), "2".into())])
        );
        assert_eq!(e.cwd, Some(PathBuf::from("/work")));
        // The form sends empty optional text fields.
        let e = check_agent("k", &json!({"command": "agy", "mode": "", "cwd": ""})).unwrap();
        assert_eq!((e.mode, e.cwd), (None, None));
    }

    #[test]
    fn disabled_entries_are_kept_with_the_flag() {
        let s = settings(json!({"agents": {
            "off": {"command": "agy", "disabled": true},
            "on": {"command": "agy", "disabled": false}
        }}));
        assert_eq!(s.issues, vec![]);
        assert!(s.agents["off"].disabled);
        assert!(!s.agents["on"].disabled);
    }

    #[test]
    fn bad_timeouts_fall_back_to_the_defaults_with_an_issue() {
        for bad in [
            json!(0),
            json!(-1),
            json!("x"),
            json!(1.5),
            json!(MAX_TIMEOUT_S + 1),
            json!(u64::MAX),
        ] {
            let s = settings(json!({"idle_timeout_s": bad, "turn_idle_timeout_s": bad}));
            assert_eq!(s.idle_timeout, Duration::from_secs(600), "{bad}");
            assert_eq!(s.turn_idle_timeout, Duration::from_secs(900), "{bad}");
            assert_eq!(
                issue_paths(&s.issues),
                vec!["idle_timeout_s", "turn_idle_timeout_s"],
                "{bad}"
            );
        }
        let s = settings(json!({"idle_timeout_s": 5, "turn_idle_timeout_s": 7}));
        assert_eq!(s.issues, vec![]);
        assert_eq!(s.idle_timeout, Duration::from_secs(5));
        assert_eq!(s.turn_idle_timeout, Duration::from_secs(7));
        let s = settings(json!({"turn_idle_timeout_s": MAX_TIMEOUT_S}));
        assert_eq!(s.issues, vec![]);
        assert_eq!(s.turn_idle_timeout, Duration::from_secs(MAX_TIMEOUT_S));
    }

    #[test]
    fn fingerprint_covers_command_args_env_only() {
        let base = check_agent(
            "k",
            &json!({"command": "agy", "args": ["acp"], "env": {"A": "1"}}),
        )
        .unwrap();
        let fp = base.fingerprint();
        assert_eq!(fp.len(), 64);
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit()));

        let changed = |f: fn(&mut AgentEntry)| {
            let mut e = base.clone();
            f(&mut e);
            e.fingerprint()
        };
        assert_ne!(changed(|e| e.command = "other".into()), fp);
        assert_ne!(changed(|e| e.args.push("--x".into())), fp);
        assert_ne!(
            changed(|e| {
                e.env.insert("B".into(), "2".into());
            }),
            fp
        );
        assert_eq!(changed(|e| e.name = "Other".into()), fp);
        assert_eq!(changed(|e| e.mode = Some("auto".into())), fp);
        assert_eq!(changed(|e| e.cwd = Some("/w".into())), fp);
        assert_eq!(changed(|e| e.disabled = true), fp);
        assert_eq!(changed(|e| e.builtin = true), fp);
        assert_eq!(changed(|e| e.key = "other".into()), fp);
    }

    #[test]
    fn iii_cli_is_on_by_default() {
        assert!(settings(json!({})).iii_cli);
        assert!(settings(json!({"iii_cli": null})).iii_cli);
    }

    #[test]
    fn iii_cli_reads_true_and_false() {
        let s = settings(json!({"iii_cli": false}));
        assert_eq!((s.iii_cli, s.issues), (false, vec![]));
        let s = settings(json!({"iii_cli": true}));
        assert_eq!((s.iii_cli, s.issues), (true, vec![]));
    }

    #[test]
    fn a_wrong_iii_cli_is_an_issue_and_reads_as_on() {
        for bad in [json!("no"), json!(0), json!([])] {
            let s = settings(json!({ "iii_cli": bad }));
            assert!(s.iii_cli, "{bad}");
            assert_eq!(
                s.issues,
                vec![issue(
                    "iii_cli",
                    "Tell agents about the iii command line tool must be true or false."
                )],
                "{bad}"
            );
        }
    }

    #[test]
    fn iii_cli_does_not_change_an_agents_fingerprint() {
        let agent = json!({"command": "agy", "env": {"A": "1"}});
        let on = settings(json!({"iii_cli": true, "agents": {"k": agent}}));
        let off = settings(json!({"iii_cli": false, "agents": {"k": agent}}));
        assert_eq!(on.agents["k"].fingerprint(), off.agents["k"].fingerprint());
    }

    #[test]
    fn auto_allow_follows_the_chat_by_default() {
        for unset in [
            json!({}),
            json!({"auto_allow": null}),
            json!({"auto_allow": "chat"}),
        ] {
            let s = settings(unset);
            assert_eq!((s.auto_allow, s.issues), (AutoAllow::Chat, vec![]));
        }
    }

    #[test]
    fn auto_allow_reads_true_and_false() {
        let s = settings(json!({"auto_allow": true}));
        assert_eq!((s.auto_allow, s.issues), (AutoAllow::All, vec![]));
        let s = settings(json!({"auto_allow": false}));
        assert_eq!((s.auto_allow, s.issues), (AutoAllow::Off, vec![]));
    }

    #[test]
    fn auto_allow_reads_edits() {
        let s = settings(json!({"auto_allow": "edits"}));
        assert_eq!((s.auto_allow, s.issues), (AutoAllow::Edits, vec![]));
    }

    #[test]
    fn a_stricter_level_is_smaller() {
        use AutoAllow::{All, Chat, Edits, Off};
        assert!(Off < Chat && Chat < Edits && Edits < All);
        assert_eq!(
            [All, Edits, Chat, Off].map(AutoAllow::to_json),
            [json!(true), json!("edits"), json!("chat"), json!(false)]
        );
    }

    #[test]
    fn a_wrong_auto_allow_is_an_issue_and_allows_nothing() {
        let wrong = [
            json!("true"),
            json!("all"),
            json!("Edits"),
            json!(""),
            json!(1),
            json!({}),
        ];
        for bad in wrong {
            let s = settings(json!({ "auto_allow": bad }));
            assert_eq!(s.auto_allow, AutoAllow::Unread, "{bad}");
            assert_eq!(s.auto_allow.to_json(), json!(false), "{bad}");
            assert_eq!(
                s.issues,
                vec![issue(
                    "auto_allow",
                    "Permission requests must be true, false, \"edits\" or \"chat\"."
                )],
                "{bad}"
            );
        }
    }

    #[test]
    fn auto_allow_does_not_change_an_agents_fingerprint() {
        let agent = json!({"command": "agy", "env": {"A": "1"}});
        let on = settings(json!({"auto_allow": true, "agents": {"k": agent}}));
        let off = settings(json!({"auto_allow": false, "agents": {"k": agent}}));
        assert_eq!(on.agents["k"].fingerprint(), off.agents["k"].fingerprint());
    }

    #[test]
    fn protocol_v2_is_on_by_default_and_reads_true_and_false() {
        let s = settings(json!({}));
        assert_eq!((s.protocol_v2, s.issues), (true, vec![]));
        assert!(settings(json!({"protocol_v2": null})).protocol_v2);
        let s = settings(json!({"protocol_v2": false}));
        assert_eq!((s.protocol_v2, s.issues), (false, vec![]));
    }

    /// An old configuration or a typo must keep pi-acp.
    #[test]
    fn pi_rpc_requires_an_explicit_yes() {
        for (raw, on, issues) in [
            (json!({}), false, 0),
            (json!({"pi_rpc": null}), false, 0),
            (json!({"pi_rpc": false}), false, 0),
            (json!({"pi_rpc": true}), true, 0),
            (json!({"pi_rpc": "yes"}), false, 1),
        ] {
            let s = settings(raw.clone());
            assert_eq!((s.pi_rpc, s.issues.len()), (on, issues), "{raw}");
        }
    }

    #[test]
    fn opencode_server_requires_an_explicit_true() {
        for value in [Value::Null, json!("yes"), json!(false), json!(true)] {
            let s = settings(json!({"opencode_server": value}));
            assert_eq!(s.opencode_server, value == true);
            assert_eq!(!s.issues.is_empty(), value == "yes");
        }
        assert!(!settings(json!({})).opencode_server);
    }

    #[test]
    fn codex_app_server_is_off_by_default_and_when_mistyped() {
        for (raw, on, issues) in [
            (json!({}), false, 0),
            (json!({"codex_app_server": null}), false, 0),
            (json!({"codex_app_server": true}), true, 0),
            (json!({"codex_app_server": "yes"}), false, 1),
        ] {
            let s = settings(raw.clone());
            assert_eq!((s.codex_app_server, s.issues.len()), (on, issues), "{raw}");
        }
    }

    #[test]
    fn a_wrong_protocol_v2_is_an_issue_and_reads_as_on() {
        let s = settings(json!({"protocol_v2": "no"}));
        assert!(s.protocol_v2);
        assert_eq!(
            s.issues,
            vec![issue(
                "protocol_v2",
                "Speak ACP v2 with the agents that know it must be true or false."
            )]
        );
    }

    #[test]
    fn a_persons_entry_wants_v1_and_protocol_is_not_in_the_fingerprint() {
        let s = settings(json!({"agents": {"k": {"command": "agy"}}}));
        assert_eq!(s.agents["k"].protocol, 1);
        let mut v2 = s.agents["k"].clone();
        v2.protocol = 2;
        assert_eq!(v2.fingerprint(), s.agents["k"].fingerprint());
    }

    #[test]
    fn login_shell_path_is_on_by_default() {
        let s = settings(json!({}));
        assert_eq!((s.login_shell_path, s.issues), (true, vec![]));
        assert!(settings(json!({"login_shell_path": null})).login_shell_path);
    }

    #[test]
    fn login_shell_path_reads_true_and_false() {
        let s = settings(json!({"login_shell_path": true}));
        assert_eq!((s.login_shell_path, s.issues), (true, vec![]));
        let s = settings(json!({"login_shell_path": false}));
        assert_eq!((s.login_shell_path, s.issues), (false, vec![]));
    }

    #[test]
    fn a_wrong_login_shell_path_is_an_issue_and_reads_as_off() {
        for bad in [json!("true"), json!(1), json!({})] {
            let s = settings(json!({ "login_shell_path": bad }));
            assert!(!s.login_shell_path, "{bad}");
            assert_eq!(
                s.issues,
                vec![issue(
                    "login_shell_path",
                    "Read PATH from the login shell must be true or false."
                )],
                "{bad}"
            );
        }
    }

    #[test]
    fn auto_detect_is_on_by_default() {
        let s = settings(json!({}));
        assert_eq!((s.auto_detect, s.issues), (true, vec![]));
        assert!(settings(json!({"auto_detect": null})).auto_detect);
    }

    #[test]
    fn auto_detect_reads_true_and_false() {
        let s = settings(json!({"auto_detect": true}));
        assert_eq!((s.auto_detect, s.issues), (true, vec![]));
        let s = settings(json!({"auto_detect": false}));
        assert_eq!((s.auto_detect, s.issues), (false, vec![]));
    }

    #[test]
    fn a_wrong_auto_detect_is_an_issue_and_reads_as_off() {
        for bad in [json!("true"), json!(1), json!({})] {
            let s = settings(json!({ "auto_detect": bad }));
            assert!(!s.auto_detect, "{bad}");
            assert_eq!(
                s.issues,
                vec![issue(
                    "auto_detect",
                    "Find installed agent CLIs must be true or false."
                )],
                "{bad}"
            );
        }
    }

    #[test]
    fn a_disabled_entry_may_omit_name_and_command() {
        for raw in [
            json!({"disabled": true}),
            json!({"disabled": true, "command": ""}),
            json!({"disabled": true, "command": "  "}),
            json!({"disabled": true, "command": null}),
        ] {
            let e = check_agent("gemini", &raw).unwrap_or_else(|i| panic!("{raw}: {i:?}"));
            assert_eq!(e.command, "", "{raw}");
            assert_eq!(e.name, "gemini", "{raw}");
            assert!(e.disabled, "{raw}");
            assert!(!e.builtin, "{raw}");
        }
        let s = settings(json!({"agents": {"gemini": {"disabled": true}}}));
        assert_eq!(s.issues, vec![]);
        assert!(s.agents["gemini"].disabled);
    }

    #[test]
    fn a_disabled_entry_with_a_bad_command_is_still_an_issue() {
        for bad in [json!("./rel"), json!(5)] {
            let issues = entry_issues("k", json!({"disabled": true, "command": bad}));
            assert_eq!(issue_paths(&issues), vec!["agents.k.command"], "{bad}");
        }
    }

    #[test]
    fn an_enabled_entry_still_needs_a_command() {
        for raw in [
            json!({}),
            json!({"disabled": false}),
            json!({"command": ""}),
            json!({"disabled": false, "command": null}),
        ] {
            let issues = entry_issues("k", raw.clone());
            assert_eq!(issue_paths(&issues), vec!["agents.k.command"], "{raw}");
            assert_eq!(
                issues[0].message,
                "The command must be a program on the worker's PATH, such as `opencode`, or an absolute path.",
                "{raw}"
            );
        }
        // A wrong `disabled` does not let the command go.
        let issues = entry_issues("k", json!({"disabled": "yes"}));
        assert_eq!(
            issue_paths(&issues),
            vec!["agents.k.disabled", "agents.k.command"]
        );
    }

    #[test]
    fn harness_id_is_acp_dash_key() {
        let e = check_agent("antigravity", &json!({"command": "agy"})).unwrap();
        assert_eq!(e.harness_id(), "acp-antigravity");
    }

    #[test]
    fn an_entry_that_runs_claude_codes_adapter_is_refused_under_any_key() {
        let package = "@agentclientprotocol/claude-agent-acp";
        let cases = [
            (json!({"command": "claude-agent-acp"}), "`claude-agent-acp`"),
            (
                json!({"command": "/opt/claude-agent-acp-linux-x64/claude-agent-acp", "args": []}),
                "`claude-agent-acp`",
            ),
            (
                json!({"command": "npx", "args": ["-y", format!("{package}@0.114.0")]}),
                "`@agentclientprotocol/claude-agent-acp`",
            ),
            (
                json!({"command": "npx", "args": ["--prefix=/usr", "-y", package]}),
                "`@agentclientprotocol/claude-agent-acp`",
            ),
            (
                json!({"command": "npm", "args": ["exec", format!("--package={package}@0.114.0"), "--", "claude-agent-acp"]}),
                "`@agentclientprotocol/claude-agent-acp`",
            ),
            (
                json!({"command": "npx", "args": ["-p", format!("cc@npm:{package}"), "cc"]}),
                "`@agentclientprotocol/claude-agent-acp`",
            ),
            (
                json!({"command": "node", "args": [format!("/usr/lib/node_modules/{package}/dist/index.js")]}),
                "`@agentclientprotocol/claude-agent-acp`",
            ),
            (
                json!({"command": "bunx", "args": ["@zed-industries/claude-code-acp@0.5.0"]}),
                "`@zed-industries/claude-code-acp`",
            ),
            (json!({"command": "claude-code-acp"}), "`claude-code-acp`"),
            (
                json!({"command": "/home/u/bin/claude-code-acp"}),
                "`claude-code-acp`",
            ),
            (
                json!({"command": "/home/u/bin/cc.sh", "env": {"CLAUDE_CODE_EXECUTABLE": "/usr/bin/claude"}}),
                "`CLAUDE_CODE_EXECUTABLE` in its `env`",
            ),
            // Disabled, or with fields that fail their own checks: the
            // adapter is the one issue.
            (
                json!({"command": "claude-agent-acp", "disabled": true}),
                "`claude-agent-acp`",
            ),
            (
                json!({"command": "claude-agent-acp", "args": [5], "name": 7}),
                "`claude-agent-acp`",
            ),
        ];
        for key in ["claude", "mine", "codex"] {
            for (raw, how) in &cases {
                let issues = entry_issues(key, raw.clone());
                assert_eq!(
                    issues,
                    vec![issue(
                        format!("agents.{key}"),
                        format!(
                            "The agent `{key}` runs Claude Code's ACP adapter ({how}), which acp-client does not start. \
                             Claude Code runs as the `claude-code` Chat harness, from the provider-claude-code worker."
                        )
                    )],
                    "{key}: {raw}"
                );
            }
        }
        // Skipped with an issue while the other entries load.
        let s = settings(json!({"agents": {
            "claude": {"command": "claude-agent-acp"},
            "mine": {"command": "npx", "args": ["-y", package]},
            "opencode": {"command": "opencode", "args": ["acp"]}
        }}));
        assert_eq!(s.agents.keys().collect::<Vec<_>>(), vec!["opencode"]);
        assert_eq!(issue_paths(&s.issues), vec!["agents.claude", "agents.mine"]);
    }

    #[test]
    fn the_key_claude_stays_usable_for_an_agent_that_is_not_the_adapter() {
        // The old way to turn the built-in off still loads, with nothing to turn off.
        let s = settings(json!({"agents": {"claude": {"disabled": true}}}));
        assert_eq!(s.issues, vec![]);
        assert!(s.agents["claude"].disabled);
        for raw in [
            json!({"command": "/opt/bin/my-agent", "args": ["acp"]}),
            json!({"command": "claude"}),
            json!({"command": "claude-agent-acp-extra"}),
            json!({"command": "npx", "args": ["-y", "@agentclientprotocol/claude-agent-acp-extra"]}),
            json!({"command": "npx", "args": ["--package=@agentclientprotocol/claude-agent-acp-extra"]}),
            json!({"command": "npx", "args": ["-y", "@agentclientprotocol/codex-acp"]}),
            json!({"command": "my-agent", "env": {"CLAUDE_CONFIG_DIR": "/home/u/.claude"}}),
        ] {
            let e = check_agent("claude", &raw).unwrap_or_else(|i| panic!("{raw}: {i:?}"));
            assert_eq!(e.harness_id(), "acp-claude", "{raw}");
        }
    }

    #[test]
    fn underscore_and_unknown_fields_are_ignored() {
        let s = settings(json!({
            "_caller_worker_id": "w",
            "other": 1,
            "agents": {"k": {"command": "agy", "_caller_worker_id": "w", "extra": [1]}}
        }));
        assert_eq!(s.issues, vec![]);
        assert_eq!(s.agents.keys().collect::<Vec<_>>(), vec!["k"]);
    }
}
