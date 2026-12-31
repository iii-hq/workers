//! What the Chat's pickers offer for this harness: the models and efforts
//! (`<ns>::harness::models`) and the slash commands (`<ns>::harness::commands`).
//!
//! A model or effort picked in the Chat reaches `claude` as `--model` and
//! `--effort` when the worker (re)starts it, never as `/model` or `/effort`:
//! in the interactive CLI those two save the person's default for every new
//! session (`~/.claude/settings.json`), which a Chat picker must not change.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::future::poll_fn;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::cli::config::PROVIDER;
use crate::cli::js::{self, clip};

struct Model {
    id: &'static str,
    /// The name `claude --model` resolves to this model, on the newest of each family.
    alias: Option<&'static str>,
    display_name: &'static str,
}

#[rustfmt::skip]
const MODELS: [Model; 6] = [
    Model { id: "claude-opus-5-6", alias: Some("opus"), display_name: "Opus 5.6" },
    Model { id: "claude-sonnet-5-6", alias: Some("sonnet"), display_name: "Sonnet 5.6" },
    Model { id: "claude-haiku-5-5", alias: Some("haiku"), display_name: "Haiku 5.5" },
    Model { id: "claude-fable-5-2", alias: Some("fable"), display_name: "Fable 5.2" },
    Model { id: "claude-opus-5-5", alias: None, display_name: "Opus 5.5" },
    Model { id: "claude-sonnet-5-5", alias: None, display_name: "Sonnet 5.5" },
];

/// The efforts `claude --effort` takes that the Chat's thinking levels can name (`max` has no level).
const EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];
const WINDOW: u64 = 1_000_000;

fn read_json(file: &Path) -> Option<Value> {
    let bytes = fs::read(file).ok()?;
    serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok()
}

/// The person's `settings.json`; a missing or broken one reads as no settings.
fn settings(config_dir: &Path) -> Value {
    read_json(&config_dir.join("settings.json")).unwrap_or(Value::Null)
}

static BRACKET_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\[{}*\]$", js::DOT)).unwrap());

/// A model id for a name from Claude Code's settings or a send (`opus`, `opus[1m]`, `claude-opus-5-6`).
pub fn model_id(name: &str) -> Option<String> {
    let bare = BRACKET_SUFFIX.replace(name, "");
    let bare = js::trim(&bare);
    if bare.is_empty() {
        return None;
    }
    let known = MODELS
        .iter()
        .find(|m| m.id == bare || m.alias == Some(bare));
    Some(known.map_or(bare, |m| m.id).to_string())
}

pub fn model_name(id: &str) -> String {
    MODELS
        .iter()
        .find(|m| m.id == id)
        .map_or(id, |m| m.display_name)
        .to_string()
}

/// The smallest auto-compact window Claude Code takes: a smaller setting is
/// ignored, a smaller `CLAUDE_CODE_AUTO_COMPACT_WINDOW` reads as this.
const MIN_WINDOW: u64 = 100_000;
/// The variable that overrides every auto-compact setting.
const WINDOW_VAR: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";

/// An `autoCompactWindow` setting: an integer of at least 100k. `"auto"`,
/// a number in a string, a fraction and anything smaller are not sizes.
fn setting_size(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    (n.is_finite() && n.fract() == 0.0 && n >= MIN_WINDOW as f64).then_some(n as u64)
}

/// `CLAUDE_CODE_AUTO_COMPACT_WINDOW` as Claude Code reads it: tokens, with
/// `k` or `m` after them, commas and decimals allowed (`200k`, `0.3m`,
/// `300,000`, `1e6`); below 100k it is 100k; zero, negative or not a number,
/// it is ignored.
fn var_size(value: &Value) -> Option<u64> {
    let text = match value {
        Value::String(s) => s.replace(',', ""),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let text = js::trim(&text).to_ascii_lowercase();
    let (number, scale) = if let Some(n) = text.strip_suffix('k') {
        (n, 1e3)
    } else if let Some(n) = text.strip_suffix('m') {
        (n, 1e6)
    } else {
        (text.as_str(), 1.0)
    };
    let tokens = js::trim(number).parse::<f64>().ok()? * scale;
    (tokens.is_finite() && tokens >= 1.0).then(|| (tokens as u64).max(MIN_WINDOW))
}

/// The per-model `autoCompactWindow` for `id`: `Some(None)` for `"auto"` (the
/// model's own window), `Some(Some(n))` for a size, `None` when no entry for
/// the model names one. An entry's key is the model id, its alias or either
/// with `[1m]`; the id's own entry is read first.
fn model_setting(settings: &Value, id: &str) -> Option<Option<u64>> {
    let entries = settings.get("modelSettings")?.as_object()?;
    let exact = entries.get(id).into_iter();
    let others = entries
        .iter()
        .filter(|(key, _)| key.as_str() != id && model_id(key).as_deref() == Some(id))
        .map(|(_, entry)| entry);
    exact.chain(others).find_map(|entry| {
        let window = entry.get("autoCompactWindow")?;
        if window.as_str() == Some("auto") {
            return Some(None);
        }
        setting_size(window).map(Some)
    })
}

/// The window Claude Code auto-compacts `id` at, as `/autocompact` reports it
/// (Claude Code 2.1.346): `CLAUDE_CODE_AUTO_COMPACT_WINDOW` from the
/// settings' `env` (the worker starts `claude` without its own copy), else
/// the model's `modelSettings` entry (`"auto"` there is the model's window,
/// whatever the top level says), else the top-level `autoCompactWindow`,
/// else the model's window; never more than the model's window. Haiku 5.5,
/// Sonnet 5.5 and 5.6, Opus 5.5 and 5.6 and Fable 5.2 all have a 1M window, which `"auto"`
/// picks too.
fn window_in(settings: &Value, id: &str) -> u64 {
    let var = settings
        .get("env")
        .and_then(|env| env.get(WINDOW_VAR))
        .and_then(var_size);
    let window = var
        .or_else(|| match model_setting(settings, id) {
            Some(size) => size,
            None => settings.get("autoCompactWindow").and_then(setting_size),
        })
        .unwrap_or(WINDOW);
    window.min(WINDOW)
}

/// The context window the Chat's meter shows for `id`: where Claude Code auto-compacts it ([`window_in`]).
pub fn context_window(config_dir: &Path, id: &str) -> u64 {
    window_in(&settings(config_dir), id)
}

/// `<ns>::harness::models`: Claude Code's models, the person's default first in the provider row.
pub fn model_list(config_dir: &Path) -> Value {
    let settings = settings(config_dir);
    let default_model =
        model_id(&js::or_empty(settings.get("model"))).unwrap_or_else(|| MODELS[0].id.to_string());
    let default_effort = settings
        .get("modelSettings")
        .and_then(|m| m.get(&default_model))
        .and_then(|m| m.get("effortLevel"))
        .and_then(Value::as_str)
        .filter(|effort| EFFORTS.contains(effort));
    let mut provider = json!({
        "id": PROVIDER,
        "display_name": "Claude Code",
        "default_model": default_model,
        "icon_svg": include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.svg")),
    });
    if let Some(effort) = default_effort {
        provider["default_thinking_level"] = effort.into();
    }
    let models: Vec<Value> = MODELS
        .iter()
        .map(|m| {
            json!({
                "id": m.id,
                "provider": PROVIDER,
                "display_name": m.display_name,
                "context_window": window_in(&settings, m.id),
                "supports_thinking": true,
                "supports_thinking_off": false,
                "reasoning_efforts": EFFORTS.iter().map(|effort| json!({ "effort": effort })).collect::<Vec<_>>(),
                "supports_vision": true,
            })
        })
        .collect();
    json!({ "providers": [provider], "models": models })
}

/// `claude --effort` for a Chat thinking level (off and minimal are not Claude Code efforts: low).
pub fn effort_for(thinking_level: &str) -> Option<&'static str> {
    match thinking_level {
        "off" | "minimal" | "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "xhigh" => Some("xhigh"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Slash commands

/// Commands the Chat can send, with how Claude Code answers each from the Chat
/// (measured on 2.1.346 in the interactive CLI):
///
/// - a turn of the model (`init`, the skills…): it runs as a prompt;
/// - text in the transcript (`context`, `recap`…): the output comes back;
/// - a screen in the terminal (`status`, `usage`, `mcp`…): the worker copies
///   the screen into the Chat and closes it.
///
/// `claude-compact` is Claude Code's `/compact` under a name every harness
/// lets through: the Chat's own `/compact` reaches this worker only with
/// `harness.compact` on (the default) and a harness that passes it on
/// (chat-harnesses H21, harness 1.18.0); otherwise the harness refuses it. The worker types `/compact` in the pane
/// for either.
///
/// Left out on purpose: the ones that need the terminal or change the person's
/// setup for every session (`/model`, `/effort`: the Chat's pickers; `/clear`
/// and `/resume`: another Claude Code session the Chat does not follow;
/// `/config`, `/theme`, `/color`, `/fast`, `/output-style`, `/login`,
/// `/logout`, `/rewind`, `/export`, `/add-dir`…) and `/ultrareview` (billed
/// apart, in the cloud).
#[rustfmt::skip]
const BUILT_IN: &[(&str, &str, Option<&str>)] = &[
    ("claude-compact", "Compacts the Claude Code conversation (its /compact); after the command, say what to keep", Some("[what to keep]")),
    ("context", "Shows the conversation's context usage", None),
    ("recap", "Sums up the session in one line", None),
    ("init", "Creates a CLAUDE.md with the project's documentation", None),
    ("security-review", "Security review of the pending changes", None),
    ("doctor", "Checks the Claude Code installation and fixes what is wrong", None),
    ("insights", "Writes a report on your Claude Code sessions", None),
    ("artifacts", "Lists the published and shared artifacts (screen text)", None),
    ("slides", "Creates a slide deck (artifact) from a brief", Some("<brief>")),
    ("whiteboard", "Creates a whiteboard (artifact) from a brief", Some("<brief>")),
    ("artifact-diagramming", "Guidance for diagrams in artifacts", None),
    ("status", "Version, account, model, MCP servers and warnings (screen text)", None),
    ("usage", "Plan and session usage (screen text)", None),
    ("mcp", "MCP servers and how many tools each has (screen text)", None),
    ("skills", "Available skills and how much context each uses (screen text)", None),
    ("tasks", "This session's background tasks (screen text)", None),
    ("hooks", "Configured hooks (screen text)", None),
    ("permissions", "Permission rules (screen text)", None),
    ("list-agents", "Lists the sub-agents and the other Claude Code sessions", None),
    ("reload-skills", "Reloads the skills", None),
    ("reload-plugins", "Reloads the plugins", None),
    ("release-notes", "What's new in Claude Code's releases (screen text)", None),
    ("help", "Claude Code's shortcuts and help (screen text)", None),
];

/// The Chat's name for a Claude Code command it cannot send under its own.
pub fn alias(name: &str) -> Option<&'static str> {
    match name {
        "claude-compact" => Some("compact"),
        _ => None,
    }
}

/// Descriptions for the skills that come with Claude Code or claude.ai (theirs have none on disk).
#[rustfmt::skip]
const SKILLS: &[(&str, &str)] = &[
    ("code-review", "Reviews the current diff or a PR for bugs"),
    ("simplify", "Reviews the changes for simplifications and applies the fixes"),
    ("verify", "Tests the change for real and says whether it works"),
    ("run", "Launches and uses the project's app to see a change working"),
    ("batch", "Plans a large change; background agents open one PR each"),
    ("design", "Creates a design artifact (Claude Design) from a brief"),
    ("design-sync", "Syncs the design system with Claude Design"),
    ("dataviz", "Design guidance for charts and dashboards"),
    ("claude-api", "Apps on the Claude API: models, pricing, streaming, tools"),
    ("update-config", "Changes Claude Code's settings: hooks, permissions, variables"),
    ("fewer-permission-prompts", "Pre-approves read-only commands you use often"),
    ("loop", "Repeats a prompt or command on an interval"),
    ("schedule", "Schedules a cloud agent, recurring or at a set time"),
    ("deep-research", "Researches in depth across many sources and writes a report"),
    ("eval-builder", "Measures /code-review and the approval classifiers in this repository"),
    ("workflow-authoring", "Reference for writing Workflow scripts"),
    ("plugin-authoring", "Creates or changes a Claude Code mod (theme, panel, hook)"),
    ("claude-approvals", "Claude Approvals policy (.claude/approvals.yml)"),
    ("anthropic-skills:docs", "Editable documents on claude.ai"),
    ("anthropic-skills:docx", "Word documents (.docx)"),
    ("anthropic-skills:pdf", "Reads, merges, splits and creates PDFs"),
    ("anthropic-skills:pptx", "PowerPoint presentations (.pptx)"),
    ("anthropic-skills:xlsx", "Spreadsheets (.xlsx, .csv)"),
    ("anthropic-skills:deep-research", "Researches in depth across many sources and writes a report"),
    ("anthropic-skills:skill-creator", "Creates and improves skills"),
    ("anthropic-skills:built-in-browser", "The Claude app's built-in browser"),
    ("anthropic-skills:chrome-browser", "Claude in Chrome, in your own browser"),
    ("anthropic-skills:computer-use", "Uses the apps on your computer through the Claude app"),
    ("anthropic-skills:google-workspace", "Creates or changes Google Docs, Sheets and Slides files"),
    ("anthropic-skills:import-memory", "Imports the memory of another assistant"),
    ("anthropic-skills:morning", "The morning brief"),
];

fn skill_description(name: &str) -> Option<&'static str> {
    SKILLS
        .iter()
        .find(|(skill, _)| *skill == name)
        .map(|(_, description)| *description)
}

/// Claude Code's commands and skills that are not for the Chat.
#[rustfmt::skip]
const LEFT_OUT: &[&str] = &[
    "model", "effort", "clear", "resume", "rewind", "branch", "export", "exit", "config", "theme", "color", "fast",
    "focus", "output-style", "login", "logout", "add-dir", "rename", "copy", "plan", "autocompact", "advisor",
    "auto-mode-setup", "extra-usage", "usage-credits", "upgrade", "privacy-settings", "terminal-setup", "keybindings",
    "mobile", "radio", "chrome", "diff", "background", "teleport", "send-to-project", "feedback", "bug", "import",
    "heapdump", "debug", "design-consent", "design-revoke", "team-onboarding", "skill-doctor", "agents", "goal",
    "ultrareview", "compact", "workflow-launch-exec", "__remote-workflow", "run-skill-generator",
];

/// What the list needs of a Markdown file's front matter.
#[derive(Debug, Default, PartialEq)]
struct FrontMatter {
    name: Option<String>,
    description: Option<String>,
    argument_hint: Option<String>,
    /// `user-invocable: false`: for the model alone, no `/` command.
    model_only: bool,
}

static FRONT_MATTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A---\r?\n((?s:.)*?)\r?\n---").unwrap());
static FRONT_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\A(name|description|argument-hint|user-invocable):{s}*({d}*)\z",
        s = js::SPACE,
        d = js::DOT
    ))
    .unwrap()
});

fn front_matter(file: &Path) -> FrontMatter {
    let mut out = FrontMatter::default();
    let Ok(bytes) = fs::read(file) else {
        return out;
    };
    let text = String::from_utf8_lossy(&bytes);
    let Some(m) = FRONT_MATTER.captures(&text) else {
        return out;
    };
    let mut lines = js::lines(&m[1]).into_iter().peekable();
    while let Some(line) = lines.next() {
        let Some(field) = FRONT_FIELD.captures(line) else {
            continue;
        };
        // `description: >-`: the text is in the indented lines below, one line here.
        if matches!(js::trim(&field[2]), ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let mut text = Vec::new();
            while let Some(line) =
                lines.next_if(|l| l.starts_with([' ', '\t']) || js::trim(l).is_empty())
            {
                text.extend(Some(js::trim(line)).filter(|l| !l.is_empty()));
            }
            if &field[1] == "description" {
                out.description = Some(text.join(" "));
            }
            continue;
        }
        // One quote off each end, then the spaces: `"a b" ` keeps its last quote, as in the JS.
        let value = &field[2];
        let value = value.strip_prefix(['"', '\'']).unwrap_or(value);
        let value = value.strip_suffix(['"', '\'']).unwrap_or(value);
        let value = Some(js::trim(value).to_string());
        match &field[1] {
            "name" => out.name = value,
            "description" => out.description = value,
            "user-invocable" => {
                out.model_only = value.is_some_and(|v| v.eq_ignore_ascii_case("false"));
            }
            _ => out.argument_hint = value,
        }
    }
    out
}

/// `path.join(dir, name)` for a name from Claude Code: a leading slash stays inside `dir`.
fn inside(dir: &Path, name: &str) -> PathBuf {
    dir.join(name.trim_start_matches('/'))
}

/// `dir` is the config dir, or a plugin's folder: both are laid out alike.
fn skill_meta(dir: &Path, name: &str) -> FrontMatter {
    front_matter(&inside(&dir.join("skills"), name).join("SKILL.md"))
}

/// Claude Code names a command in a subfolder `git:push`, as it does one whose
/// file is called that.
fn command_meta(dir: &Path, name: &str) -> FrontMatter {
    let commands = dir.join("commands");
    let file = inside(&commands, &format!("{name}.md"));
    if file.is_file() {
        return front_matter(&file);
    }
    front_matter(&inside(
        &commands,
        &format!("{}.md", name.replace(':', "/")),
    ))
}

/// Claude Code's command and skill names, from the `init` of a print-mode run.
#[derive(Debug, Clone, PartialEq)]
struct Names {
    commands: Vec<String>,
    skills: Vec<String>,
    /// The person's plugins that are on: each one's name and folder.
    plugins: Vec<(String, PathBuf)>,
}

impl Names {
    /// The plugin that has the command or skill `name` (`demo:greet`), its
    /// folder, and the name inside it.
    fn plugin_of<'a>(&self, name: &'a str) -> Option<(&'a str, &Path, &'a str)> {
        let (plugin, own) = name.split_once(':')?;
        let (_, dir) = self.plugins.iter().find(|(name, _)| name == plugin)?;
        Some((plugin, dir, own))
    }
}

const NAMES_TIMEOUT: Duration = Duration::from_secs(20);
/// Node's `maxBuffer` for the run's output.
const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const LIST_TTL: Duration = Duration::from_secs(10 * 60);

/// Claude Code's own list of commands and skills: the `init` of a print-mode
/// run of a local command. The run gets an unreachable proxy, so it never
/// reaches the API (a local command needs none), and keeps no session.
async fn claude_names(
    claude_bin: &Path,
    env: &[(String, String)],
    limit: Duration,
) -> Option<Names> {
    let unreachable = "http://127.0.0.1:9";
    let mut command = Command::new(claude_bin);
    command
        .args([
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "/reload-skills",
        ])
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .envs([
            ("HTTPS_PROXY", unreachable),
            ("https_proxy", unreachable),
            ("HTTP_PROXY", unreachable),
            ("http_proxy", unreachable),
            ("NO_PROXY", ""),
            ("no_proxy", ""),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // A call dropped midway takes its run with it.
        .kill_on_drop(true);
    if let Some((_, home)) = env
        .iter()
        .rev()
        .find(|(k, _)| k == "HOME")
        .filter(|(_, home)| !home.is_empty())
    {
        command.current_dir(home);
    }
    let mut child = command.spawn().ok()?;
    // `claude -p` reads a stdin that is not a terminal; an empty one ends at once.
    drop(child.stdin.take());
    let mut stdout = child.stdout.take()?;
    let mut first_line = Vec::new();
    let run = async {
        let mut chunk = [0u8; 8192];
        let mut line_done = false;
        let mut total = 0;
        loop {
            let n = match stdout.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            total += n;
            if !line_done {
                let part = &chunk[..n];
                match part.iter().position(|&b| b == b'\n') {
                    Some(end) => {
                        first_line.extend_from_slice(&part[..end]);
                        line_done = true;
                    }
                    None => first_line.extend_from_slice(part),
                }
            }
            // Node kills a child that writes more than `maxBuffer`.
            if total > MAX_OUTPUT {
                return false;
            }
        }
        child.wait().await.is_ok()
    };
    // The output so far still counts after a timeout, as in Node's `execFile`.
    if !matches!(tokio::time::timeout(limit, run).await, Ok(true)) {
        let _ = child.kill().await;
    }
    let init: Value = serde_json::from_str(&String::from_utf8_lossy(&first_line)).ok()?;
    if init.get("type").and_then(Value::as_str) != Some("system")
        || init.get("subtype").and_then(Value::as_str) != Some("init")
    {
        return None;
    }
    let strings = |key: &str| -> Vec<String> {
        js::array(init.get(key))
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    Some(Names {
        commands: strings("slash_commands"),
        skills: strings("skills"),
        // The ones that come with Claude Code have no folder ("builtin").
        plugins: js::array(init.get("plugins"))
            .iter()
            .filter_map(|p| Some((p["name"].as_str()?, Path::new(p["path"].as_str()?))))
            .filter(|(_, dir)| dir.is_absolute())
            .map(|(name, dir)| (name.to_string(), dir.to_path_buf()))
            .collect(),
    })
}

/// The cache of one config dir and binary: the last good list, and the run in progress.
#[derive(Default)]
struct Listed {
    at: Option<Instant>,
    names: Option<Names>,
    pending: bool,
    /// Runs finished so far, so a call waiting on one knows when it ended.
    runs: u64,
    waiters: Vec<Waker>,
}

type Key = (PathBuf, PathBuf);

static LISTED: OnceLock<Mutex<HashMap<Key, Listed>>> = OnceLock::new();

fn with_listed<T>(key: &Key, f: impl FnOnce(&mut Listed) -> T) -> T {
    let mut map = LISTED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    f(map.entry(key.clone()).or_default())
}

/// The run in progress for a key. However it ends, finished or dropped, it
/// clears `pending` and wakes the calls waiting on it.
struct Run {
    key: Key,
    done: bool,
}

impl Run {
    fn finish(&mut self, fresh: Option<Names>) -> Option<Names> {
        self.done = true;
        let (names, waiters) = with_listed(&self.key, |l| {
            if let Some(names) = fresh {
                l.names = Some(names);
                l.at = Some(Instant::now());
            }
            l.pending = false;
            l.runs += 1;
            (l.names.clone(), std::mem::take(&mut l.waiters))
        });
        waiters.into_iter().for_each(Waker::wake);
        names
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.done {
            self.finish(None);
        }
    }
}

/// The names, refreshed at most every 10 minutes (the last good list meanwhile).
/// Calls during a run share its answer instead of starting another.
async fn names_for(
    claude_bin: &Path,
    key: Key,
    env: &[(String, String)],
    limit: Duration,
) -> Option<Names> {
    enum Next {
        Cached(Names),
        Wait(u64),
        Run,
    }
    let next = with_listed(&key, |l| match (&l.names, l.at) {
        (Some(names), Some(at)) if at.elapsed() < LIST_TTL => Next::Cached(names.clone()),
        _ if l.pending => Next::Wait(l.runs),
        _ => {
            l.pending = true;
            Next::Run
        }
    });
    match next {
        Next::Cached(names) => Some(names),
        Next::Wait(seen) => {
            poll_fn(|cx| {
                with_listed(&key, |l| {
                    if l.runs != seen {
                        Poll::Ready(l.names.clone())
                    } else {
                        l.waiters.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
            })
            .await
        }
        Next::Run => {
            let mut run = Run { key, done: false };
            let fresh = claude_names(claude_bin, env, limit).await;
            run.finish(fresh)
        }
    }
}

/// The command list being built: each name once, none from LEFT_OUT.
struct List {
    commands: Vec<Value>,
    seen: HashSet<String>,
}

impl List {
    fn add(&mut self, name: &str, description: Option<&str>, hint: Option<&str>) {
        if name.is_empty() || self.seen.contains(name) || LEFT_OUT.contains(&name) {
            return;
        }
        self.seen.insert(name.to_string());
        let description = match description.filter(|d| !d.is_empty()) {
            Some(description) => clip(description, 160),
            None => clip(&format!("Claude Code skill {name}"), 160),
        };
        let mut command = json!({ "name": name, "description": description });
        if let Some(hint) = hint.filter(|h| !h.is_empty()) {
            command["input_hint"] = clip(hint, 60).into();
        }
        self.commands.push(command);
    }

    /// The project's, before the others: few, and the ones the folder is
    /// about. A name that is already here stays as it is, the person's skill
    /// before the project's as in Claude Code.
    fn put_first(&mut self, project: Vec<ProjectCommand>) {
        let others = std::mem::take(&mut self.commands);
        for ProjectCommand { name, meta } in project {
            let description = meta.description.filter(|d| !d.is_empty());
            self.add(
                &name,
                Some(description.as_deref().unwrap_or("From this project")),
                meta.argument_hint.as_deref(),
            );
        }
        self.commands.extend(others);
    }
}

/// `<ns>::harness::commands`: the skills and commands of the project in
/// `cwd`, the built-in ones above, then Claude Code's skills, the commands of
/// the person's plugins and the person's own (`~/.claude/commands`), as Claude
/// Code itself lists them. `env` is the whole environment of the `claude` run.
pub async fn command_list(
    config_dir: &Path,
    claude_bin: &Path,
    env: &[(String, String)],
    cwd: Option<PathBuf>,
) -> Value {
    let home = env
        .iter()
        .rev()
        .find(|(k, _)| k == "HOME")
        .map(|(_, home)| PathBuf::from(home));
    let config = config_dir.to_path_buf();
    // Off the async threads: the folder can be on a disk that answers slowly.
    let project = tokio::task::spawn_blocking(move || {
        cwd.map(|cwd| project_commands(&cwd, &config, home.as_deref()))
            .unwrap_or_default()
    });
    let (mut list, project) = tokio::join!(
        command_list_within(config_dir, claude_bin, env, NAMES_TIMEOUT),
        project
    );
    list.put_first(project.unwrap_or_default());
    json!({ "commands": list.commands })
}

/// A skill or command of the conversation's project.
struct ProjectCommand {
    name: String,
    meta: FrontMatter,
}

/// The skills and commands Claude Code reads in `cwd` beside the person's
/// (measured on 2.1.358): `.claude/skills/<name>/SKILL.md`, named by its
/// folder, and `.claude/commands/**/<name>.md`, of `cwd` and each folder above
/// it up to the repository's root, or up to the person's home outside of one.
/// The nearest of a name counts, and a skill before a command. A worktree
/// whose root has no `skills` (or no `commands`) uses the main checkout's.
///
/// Read from the disk: `claude` run in `cwd` for its own list would run the
/// project's hooks before the person has sent anything there.
fn project_commands(cwd: &Path, config_dir: &Path, home: Option<&Path>) -> Vec<ProjectCommand> {
    if !cwd.is_absolute() {
        return Vec::new();
    }
    let personal = fs::canonicalize(config_dir).ok();
    let mut folders = Vec::new();
    let mut main = None;
    for dir in cwd.ancestors().take_while(|dir| Some(*dir) != home) {
        folders.push(dir.join(".claude"));
        if dir.join(".git").exists() {
            main = main_checkout(dir).map(|main| main.join(".claude"));
            break;
        }
    }
    let of_kind = |kind: &str| -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = folders.iter().map(|dir| dir.join(kind)).collect();
        if let (Some(root), Some(main)) = (dirs.last_mut(), &main)
            && !root.is_dir()
        {
            *root = main.join(kind);
        }
        dirs.retain(|dir| {
            personal.is_none() || dir.parent().and_then(|d| fs::canonicalize(d).ok()) != personal
        });
        dirs
    };
    let mut found = Vec::new();
    for dir in of_kind("skills") {
        for (name, _) in sorted_entries(&dir) {
            let file = dir.join(&name).join("SKILL.md");
            if file.is_file() {
                let meta = front_matter(&file);
                found.push(ProjectCommand { name, meta });
            }
        }
    }
    for dir in of_kind("commands") {
        commands_under(&dir, "", COMMAND_DEPTH, &mut found);
    }
    // A name with a space cannot be typed as a command.
    found.retain(|c| !c.meta.model_only && !c.name.contains(char::is_whitespace));
    found
}

/// How deep a command's subfolders are read: a link to a folder above ends here.
const COMMAND_DEPTH: usize = 4;

/// The commands in `dir`, those of its subfolders named `git:push`.
fn commands_under(dir: &Path, prefix: &str, depth: usize, found: &mut Vec<ProjectCommand>) {
    for (entry, _) in sorted_entries(dir) {
        let path = dir.join(&entry);
        if path.is_dir() {
            if depth > 1 {
                commands_under(&path, &format!("{prefix}{entry}:"), depth - 1, found);
            }
        } else if let Some(name) = entry.strip_suffix(".md") {
            found.push(ProjectCommand {
                name: format!("{prefix}{name}"),
                meta: front_matter(&path),
            });
        }
    }
}

/// The main checkout of the worktree at `root`, whose `.git` is a file:
/// `gitdir: <main>/.git/worktrees/<name>`. None for a main checkout, nor for a
/// submodule (`.git/modules/<name>`).
fn main_checkout(root: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(root.join(".git")).ok()?;
    let gitdir = root.join(text.trim().strip_prefix("gitdir:")?.trim());
    let git = gitdir
        .parent()
        .filter(|dir| dir.ends_with(".git/worktrees"))?;
    Some(git.parent()?.parent()?.to_path_buf())
}

async fn command_list_within(
    config_dir: &Path,
    claude_bin: &Path,
    env: &[(String, String)],
    limit: Duration,
) -> List {
    let mut list = List {
        commands: Vec::new(),
        seen: HashSet::new(),
    };
    for &(name, description, hint) in BUILT_IN {
        let mut command = json!({ "name": name, "description": description });
        if let Some(hint) = hint {
            command["input_hint"] = hint.into();
        }
        list.commands.push(command);
        list.seen.insert(name.to_string());
    }
    let key = (config_dir.to_path_buf(), claude_bin.to_path_buf());
    if let Some(names) = names_for(claude_bin, key, env, limit).await {
        for name in &names.skills {
            let (dir, own) = match names.plugin_of(name) {
                Some((_, dir, own)) => (dir, own),
                None => (config_dir, name.as_str()),
            };
            let meta = skill_meta(dir, own);
            let description = skill_description(name).or(meta.description.as_deref());
            list.add(name, description, meta.argument_hint.as_deref());
        }
        // The commands of the person's plugins, and the person's own (the
        // built-in ones not above stay out).
        for name in &names.commands {
            if let Some((plugin, dir, own)) = names.plugin_of(name) {
                let meta = command_meta(dir, own);
                let from = format!("From the {plugin} plugin");
                let description = meta.description.filter(|d| !d.is_empty()).unwrap_or(from);
                list.add(name, Some(&description), meta.argument_hint.as_deref());
                continue;
            }
            let meta = command_meta(config_dir, name);
            let known = skill_description(name);
            if known.is_some() || meta.description.as_deref().is_some_and(|d| !d.is_empty()) {
                list.add(
                    name,
                    known.or(meta.description.as_deref()),
                    meta.argument_hint.as_deref(),
                );
            }
        }
        return list;
    }
    // Claude Code did not answer: the person's skills and commands from disk.
    for (name, kind) in sorted_entries(&config_dir.join("skills")) {
        if !kind.is_dir() && !kind.is_symlink() {
            continue;
        }
        let meta = skill_meta(config_dir, &name);
        if let Some(description) = meta.description.as_deref().filter(|d| !d.is_empty()) {
            let shown = meta
                .name
                .as_deref()
                .filter(|n| !n.is_empty())
                .unwrap_or(&name);
            list.add(shown, Some(description), meta.argument_hint.as_deref());
        }
    }
    for (file, _) in sorted_entries(&config_dir.join("commands")) {
        let Some(name) = file.strip_suffix(".md") else {
            continue;
        };
        let meta = command_meta(config_dir, name);
        list.add(
            name,
            meta.description.as_deref(),
            meta.argument_hint.as_deref(),
        );
    }
    list
}

/// A folder's entries in byte order, as Node's `readdirSync` lists them; none when it cannot be read.
fn sorted_entries(dir: &Path) -> Vec<(String, fs::FileType)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| Some((entry.file_name(), entry.file_type().ok()?)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter()
        .map(|(name, kind)| (name.to_string_lossy().into_owned(), kind))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A folder of its own under the temp dir, removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let n = COUNT.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir()
                .join(format!("claude-code-pure-{}-{tag}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A config dir with skills and commands on disk, a home and a fake `claude`.
    struct Fixture {
        dir: TempDir,
    }

    const INIT: &str = r#"{"type":"system","subtype":"init","slash_commands":["model","deploy","notes","quoted","simplify","compact","init","context"],"skills":["simplify","alpha","beta","init","model","anthropic-skills:pdf","unknown-skill","verbose","linked"]}"#;

    impl Fixture {
        fn new(tag: &str) -> Self {
            let dir = TempDir::new(tag);
            let cfg = dir.0.join("cfg");
            write(
                &cfg.join("skills/alpha/SKILL.md"),
                "---\nname: alpha\ndescription: \"Does alpha\"\nargument-hint: '<file>'\n---\n# Alpha\n",
            );
            write(
                &cfg.join("skills/beta/SKILL.md"),
                "---\r\nname: beta-renamed\r\ndescription: Does beta\r\n---\r\n",
            );
            write(
                &cfg.join("skills/nodesc/SKILL.md"),
                "---\nname: nodesc\n---\n",
            );
            write(
                &cfg.join("skills/verbose/SKILL.md"),
                &format!(
                    "---\ndescription:   {}\nargument-hint: {}\n---\n",
                    "keyword ".repeat(30),
                    "arg ".repeat(20)
                ),
            );
            write(
                &dir.0.join("linked-target/SKILL.md"),
                "---\ndescription: Linked\n---\n",
            );
            symlink("../../linked-target", cfg.join("skills/linked")).unwrap();
            write(&cfg.join("skills/file.txt"), "x");
            write(
                &cfg.join("commands/deploy.md"),
                "---\ndescription: Deploys\nargument-hint: [environment]\n---\nBody\n",
            );
            write(&cfg.join("commands/notes.md"), "no front matter\n");
            write(&cfg.join("commands/readme.txt"), "x\n");
            write(
                &cfg.join("commands/quoted.md"),
                "---\ndescription: \"Quote' \nname: x\n---\n",
            );
            fs::create_dir_all(dir.0.join("home")).unwrap();
            Self { dir }
        }

        fn cfg(&self) -> PathBuf {
            self.dir.0.join("cfg")
        }

        fn home(&self) -> PathBuf {
            self.dir.0.join("home")
        }

        /// The child's whole environment; `OUT` is where a fake `claude` leaves what it saw.
        fn env(&self) -> Vec<(String, String)> {
            vec![
                ("HOME".into(), self.home().to_string_lossy().into_owned()),
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("OUT".into(), self.dir.0.to_string_lossy().into_owned()),
            ]
        }

        /// A fake `claude`: a shell script with `body`.
        /// A fake `claude` running `body`. The executable is written once
        /// and only reads `claude.sh`, which later calls rewrite: an
        /// executable rewritten right before it runs can fail with "text
        /// file busy" while another test's child, forked meanwhile, still
        /// holds it open for writing.
        fn claude(&self, body: &str) -> PathBuf {
            let bin = self.dir.0.join("claude");
            write(&self.dir.0.join("claude.sh"), &format!("{body}\n"));
            if !bin.exists() {
                write(&bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n");
                fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            }
            bin
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.dir.0.join(name)).unwrap_or_default()
        }

        async fn list(&self, bin: &Path, limit: Duration) -> Vec<Value> {
            let commands = command_list_within(&self.cfg(), bin, &self.env(), limit)
                .await
                .commands;
            let names: Vec<&str> = commands[..BUILT_IN.len()]
                .iter()
                .map(|c| c["name"].as_str().unwrap())
                .collect();
            assert_eq!(
                names,
                BUILT_IN
                    .iter()
                    .map(|(name, _, _)| *name)
                    .collect::<Vec<_>>()
            );
            commands[BUILT_IN.len()..].to_vec()
        }
    }

    fn print_init(extra: &str) -> String {
        format!("{extra}\nprintf '%s\\n' '{INIT}' '{{\"type\":\"result\"}}'")
    }

    fn verbose() -> Value {
        json!({
            "name": "verbose",
            "description": format!("{}…", "keyword ".repeat(20).trim_end()),
            "input_hint": format!("{}…", "arg ".repeat(15).trim_end()),
        })
    }

    /// The list `catalog.mjs` gave for the fixture with Claude Code's answer.
    fn from_claude() -> Vec<Value> {
        vec![
            json!({ "name": "simplify", "description": "Reviews the changes for simplifications and applies the fixes" }),
            json!({ "name": "alpha", "description": "Does alpha", "input_hint": "<file>" }),
            json!({ "name": "beta", "description": "Does beta" }),
            json!({ "name": "anthropic-skills:pdf", "description": "Reads, merges, splits and creates PDFs" }),
            json!({ "name": "unknown-skill", "description": "Claude Code skill unknown-skill" }),
            verbose(),
            json!({ "name": "linked", "description": "Linked" }),
            json!({ "name": "deploy", "description": "Deploys", "input_hint": "[environment]" }),
            json!({ "name": "quoted", "description": "Quote'" }),
        ]
    }

    /// The list `catalog.mjs` gave for the fixture from disk.
    fn from_disk() -> Vec<Value> {
        vec![
            json!({ "name": "alpha", "description": "Does alpha", "input_hint": "<file>" }),
            json!({ "name": "beta-renamed", "description": "Does beta" }),
            json!({ "name": "linked", "description": "Linked" }),
            verbose(),
            json!({ "name": "deploy", "description": "Deploys", "input_hint": "[environment]" }),
            json!({ "name": "notes", "description": "Claude Code skill notes" }),
            json!({ "name": "quoted", "description": "Quote'" }),
        ]
    }

    #[test]
    fn model_names_and_efforts() {
        for (name, expected) in [
            ("opus", Some("claude-opus-5-6")),
            ("opus[1m]", Some("claude-opus-5-6")),
            ("sonnet", Some("claude-sonnet-5-6")),
            ("claude-opus-5-5", Some("claude-opus-5-5")),
            (" claude-sonnet-5-5 ", Some("claude-sonnet-5-5")),
            ("haiku [1m]", Some("claude-haiku-5-5")),
            ("fable", Some("claude-fable-5-2")),
            ("custom-model", Some("custom-model")),
            ("x[a]y[b]", Some("x")),
            ("", None),
            ("[1m]", None),
        ] {
            assert_eq!(model_id(name).as_deref(), expected, "{name:?}");
        }
        assert_eq!(model_name("claude-fable-5-2"), "Fable 5.2");
        assert_eq!(model_name("custom-model"), "custom-model");
        for (level, expected) in [
            ("off", Some("low")),
            ("minimal", Some("low")),
            ("low", Some("low")),
            ("medium", Some("medium")),
            ("high", Some("high")),
            ("xhigh", Some("xhigh")),
            ("max", None),
            ("", None),
        ] {
            assert_eq!(effort_for(level), expected, "{level:?}");
        }
        assert_eq!(alias("claude-compact"), Some("compact"));
        assert_eq!(alias("context"), None);
    }

    #[test]
    fn the_context_window_comes_from_the_settings() {
        let dir = TempDir::new("window");
        write(
            &dir.0.join("settings.json"),
            r#"{"modelSettings":{"claude-sonnet-5-5":{"autoCompactWindow":400000},"claude-haiku-5-5":{"autoCompactWindow":"300000"},"claude-fable-5-2":{"autoCompactWindow":0},"a":{"autoCompactWindow":123400.9},"b":{"autoCompactWindow":-5}}}"#,
        );
        for (id, expected) in [
            ("claude-sonnet-5-5", 400_000),
            // A number in a string, zero, a fraction, a negative: not sizes.
            ("claude-haiku-5-5", 1_000_000),
            ("claude-fable-5-2", 1_000_000),
            ("claude-opus-5-5", 1_000_000),
            ("a", 1_000_000),
            ("b", 1_000_000),
        ] {
            assert_eq!(context_window(&dir.0, id), expected, "{id}");
        }
        assert_eq!(
            context_window(&dir.0.join("missing"), "claude-sonnet-5-5"),
            1_000_000
        );
        write(&dir.0.join("settings.json"), "{ broken");
        assert_eq!(context_window(&dir.0, "claude-sonnet-5-5"), 1_000_000);
    }

    /// Each case is what `/autocompact` said for Haiku 5.5 on Claude Code
    /// 2.1.346 with that `settings.json` (and no variable in its environment).
    #[test]
    fn the_context_window_is_where_claude_code_auto_compacts() {
        let haiku = |settings: &str| {
            window_in(&serde_json::from_str(settings).unwrap(), "claude-haiku-5-5")
        };
        for (settings, expected) in [
            // The workstation's: the variable, and 400k for Haiku itself.
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"400000"},"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":400000}}}"#,
                400_000,
            ),
            // The VPS's: "auto" for the model replaces the top level's 400k.
            (
                r#"{"autoCompactWindow":400000,"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":"auto"}}}"#,
                1_000_000,
            ),
            (r#"{"autoCompactWindow":400000}"#, 400_000),
            (r#"{"autoCompactWindow":"auto"}"#, 1_000_000),
            (r#"{"autoCompactWindow":50000}"#, 1_000_000),
            // A per-model size that isn't one leaves the top level's.
            (
                r#"{"autoCompactWindow":400000,"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":50000}}}"#,
                400_000,
            ),
            (
                r#"{"autoCompactWindow":400000,"modelSettings":{"claude-haiku-5-5":{"effortLevel":"high"}}}"#,
                400_000,
            ),
            (
                r#"{"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":100000}}}"#,
                100_000,
            ),
            (
                r#"{"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":400000.0}}}"#,
                400_000,
            ),
            (
                r#"{"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":400000.7}}}"#,
                1_000_000,
            ),
            (
                r#"{"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":3000000}}}"#,
                1_000_000,
            ),
            // The alias and the [1m] spelling name the model too.
            (
                r#"{"modelSettings":{"haiku":{"autoCompactWindow":300000}}}"#,
                300_000,
            ),
            (
                r#"{"modelSettings":{"claude-haiku-5-5[1m]":{"autoCompactWindow":300000}}}"#,
                300_000,
            ),
            (
                r#"{"modelSettings":{"sonnet":{"autoCompactWindow":300000}}}"#,
                1_000_000,
            ),
            // The variable wins over every setting; below 100k it reads as 100k.
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"300000"},"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":400000}}}"#,
                300_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"50000"},"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":400000}}}"#,
                100_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"auto"},"modelSettings":{"claude-haiku-5-5":{"autoCompactWindow":400000}}}"#,
                400_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"0"}}"#,
                1_000_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"-5"}}"#,
                1_000_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"abc"}}"#,
                1_000_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"200k"}}"#,
                200_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"250K"}}"#,
                250_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"0.3m"}}"#,
                300_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"1m"}}"#,
                1_000_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":" 300000 "}}"#,
                300_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"300,000"}}"#,
                300_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"400000.5"}}"#,
                400_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"1e6"}}"#,
                1_000_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"2000000"}}"#,
                1_000_000,
            ),
            (
                r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":300000}}"#,
                300_000,
            ),
            ("{}", 1_000_000),
        ] {
            assert_eq!(haiku(settings), expected, "{settings}");
        }
        // The workstation's variable holds Sonnet and Fable at 400k too.
        let workstation: Value = serde_json::from_str(
            r#"{"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"400000"},"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":400000},"claude-haiku-5-5":{"autoCompactWindow":400000},"claude-fable-5-2":{"effortLevel":"xhigh"}}}"#,
        )
        .unwrap();
        for m in &MODELS {
            assert_eq!(window_in(&workstation, m.id), 400_000, "{}", m.id);
        }
        // An unknown model gets the 1M window Claude Code assumes for it.
        assert_eq!(window_in(&json!({}), "claude-foo-9"), 1_000_000);
    }

    #[test]
    fn the_model_list_files_claude_code_s_models_under_the_provider() {
        let dir = TempDir::new("models");
        write(
            &dir.0.join("settings.json"),
            r#"{"model":"sonnet[1m]","modelSettings":{"claude-sonnet-5-6":{"effortLevel":"high","autoCompactWindow":400000},"claude-haiku-5-5":{"autoCompactWindow":"300000"},"claude-fable-5-2":{"autoCompactWindow":0}}}"#,
        );
        let list = model_list(&dir.0);
        let provider = &list["providers"][0];
        assert_eq!(provider["id"], "claude-code");
        assert_eq!(provider["display_name"], "Claude Code");
        assert_eq!(provider["default_model"], "claude-sonnet-5-6");
        assert_eq!(provider["default_thinking_level"], "high");
        assert!(provider["icon_svg"].as_str().unwrap().contains("<svg"));
        let models = list["models"].as_array().unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            [
                "claude-opus-5-6",
                "claude-sonnet-5-6",
                "claude-haiku-5-5",
                "claude-fable-5-2",
                "claude-opus-5-5",
                "claude-sonnet-5-5"
            ]
        );
        assert!(models.iter().all(|m| m["provider"] == "claude-code"));
        assert_eq!(
            models[1],
            json!({
                "id": "claude-sonnet-5-6", "provider": "claude-code", "display_name": "Sonnet 5.6",
                "context_window": 400000, "supports_thinking": true, "supports_thinking_off": false,
                "reasoning_efforts": [{ "effort": "low" }, { "effort": "medium" }, { "effort": "high" }, { "effort": "xhigh" }],
                "supports_vision": true,
            })
        );
        // A number in a string is no size: Claude Code ignores it.
        assert_eq!(models[2]["context_window"], 1000000);
        assert_eq!(models[3]["context_window"], 1000000);
        let defaults = model_list(&dir.0.join("missing"));
        assert_eq!(defaults["providers"][0]["default_model"], "claude-opus-5-6");
        assert!(
            defaults["providers"][0]
                .get("default_thinking_level")
                .is_none()
        );
        assert!(
            defaults["models"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["context_window"] == 1_000_000)
        );
        // `max` is no Chat thinking level.
        write(
            &dir.0.join("settings.json"),
            r#"{"model":"haiku","modelSettings":{"claude-haiku-5-5":{"effortLevel":"max"}}}"#,
        );
        let provider = &model_list(&dir.0)["providers"][0];
        assert_eq!(provider["default_model"], "claude-haiku-5-5");
        assert!(provider.get("default_thinking_level").is_none());
    }

    #[test]
    fn front_matter_takes_name_description_and_hint() {
        let dir = TempDir::new("front");
        let parse = |text: &str| {
            let file = dir.0.join("x.md");
            write(&file, text);
            front_matter(&file)
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            parse(
                "---\nname: \"x\"\ndescription:  'Does x' \nargument-hint: <a>\nother: y\n---\nname: body\n"
            ),
            // The closing quote stays when a space follows it.
            FrontMatter {
                name: some("x"),
                description: some("Does x'"),
                argument_hint: some("<a>"),
                model_only: false,
            }
        );
        assert_eq!(
            parse("---\r\ndescription: With CRLF\r\n---\r\n").description,
            some("With CRLF")
        );
        // One quote off each end, then the spaces.
        assert_eq!(
            parse("---\ndescription: \"a\" \n---\n").description,
            some("a\"")
        );
        assert_eq!(parse("---\ndescription: \"\n---\n").description, some(""));
        assert_eq!(
            parse("no front matter\n---\ndescription: x\n---\n"),
            FrontMatter::default()
        );
        assert_eq!(
            parse("---\ndescription: never closed\n"),
            FrontMatter::default()
        );
        assert_eq!(
            front_matter(&dir.0.join("missing.md")),
            FrontMatter::default()
        );
    }

    #[tokio::test]
    async fn claude_codes_names_order_the_list() {
        let fx = Fixture::new("init");
        let bin = fx.claude(&print_init(""));
        assert_eq!(fx.list(&bin, NAMES_TIMEOUT).await, from_claude());
    }

    // Prevents: a plugin's command, or one of the person's own in a
    // subfolder, missing from the Chat's list: its short name is no command
    // when typed, and nothing there says the whole one.
    #[tokio::test]
    async fn a_plugins_commands_are_listed_by_their_whole_name() {
        let f = Fixture::new("plugins");
        let plugin = f.dir.0.join("plugin");
        write(
            &plugin.join("commands/greet.md"),
            "---\ndescription: Greets\nargument-hint: [who]\n---\nHi\n",
        );
        write(&plugin.join("commands/bare.md"), "Hi\n");
        write(
            &plugin.join("commands/sub/deep.md"),
            "---\ndescription: Goes deep\n---\n",
        );
        write(
            &plugin.join("skills/wave/SKILL.md"),
            "---\ndescription: Waves\n---\n",
        );
        write(
            &f.cfg().join("commands/git/push.md"),
            "---\ndescription: Pushes\n---\n",
        );
        write(
            &f.cfg().join("commands/git:pull.md"),
            "---\ndescription: Pulls\n---\n",
        );
        let init = json!({ "type": "system", "subtype": "init",
            "slash_commands": ["demo:greet", "demo:bare", "demo:sub:deep", "demo:wave", "git:push",
                "git:pull", "verbs:own", "model"],
            "skills": ["demo:wave"],
            "plugins": [{ "name": "demo", "path": plugin }, { "name": "verbs", "path": "builtin" }] });
        let bin = f.claude(&format!("printf '%s\\n' '{init}'"));

        assert_eq!(
            f.list(&bin, NAMES_TIMEOUT).await,
            [
                json!({ "name": "demo:wave", "description": "Waves" }),
                json!({ "name": "demo:greet", "description": "Greets", "input_hint": "[who]" }),
                json!({ "name": "demo:bare", "description": "From the demo plugin" }),
                json!({ "name": "demo:sub:deep", "description": "Goes deep" }),
                json!({ "name": "git:push", "description": "Pushes" }),
                json!({ "name": "git:pull", "description": "Pulls" }),
            ]
        );
    }

    #[tokio::test]
    async fn garbage_from_claude_falls_back_to_disk() {
        let fx = Fixture::new("garbage");
        let bin = fx.claude("echo garbage");
        assert_eq!(fx.list(&bin, NAMES_TIMEOUT).await, from_disk());
        // Another JSON line first is no `init` either.
        let fx = Fixture::new("not-init");
        let bin = fx.claude(r#"echo '{"type":"system","subtype":"other"}'"#);
        assert_eq!(fx.list(&bin, NAMES_TIMEOUT).await, from_disk());
        let fx = Fixture::new("missing-bin");
        assert_eq!(
            fx.list(&fx.dir.0.join("no-such-claude"), NAMES_TIMEOUT)
                .await,
            from_disk()
        );
    }

    #[tokio::test]
    async fn a_claude_that_hangs_is_killed_at_the_timeout() {
        let fx = Fixture::new("hang");
        let bin = fx.claude("echo $$ > \"$OUT/pid\"\nexec sleep 30");
        let started = Instant::now();
        assert_eq!(fx.list(&bin, Duration::from_millis(300)).await, from_disk());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        let pid = fx.read("pid").trim().to_string();
        assert!(!pid.is_empty());
        // Gone, or a zombie its parent has not reaped yet (`ps` reads both
        // on Linux and macOS).
        let ended = || {
            std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &pid])
                .output()
                .is_ok_and(|out| {
                    let stat = String::from_utf8_lossy(&out.stdout);
                    stat.trim().is_empty() || stat.trim_start().starts_with('Z')
                })
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while !ended() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ended(), "claude {pid} still runs");
    }

    #[tokio::test]
    async fn an_init_line_before_a_hang_still_counts() {
        // As in Node's `execFile`, the output so far reaches the callback after a timeout.
        let fx = Fixture::new("init-hang");
        let bin = fx.claude(&format!(
            "{}\nexec sleep 30",
            print_init("").replace(" '{\"type\":\"result\"}'", "")
        ));
        assert_eq!(
            fx.list(&bin, Duration::from_millis(500)).await,
            from_claude()
        );
    }

    #[tokio::test]
    async fn claude_runs_in_home_with_only_the_given_env() {
        let fx = Fixture::new("env");
        let bin = fx.claude(&print_init("pwd > \"$OUT/pwd\"\nenv > \"$OUT/env\""));
        assert_eq!(fx.list(&bin, NAMES_TIMEOUT).await, from_claude());
        // Canonical on both sides: macOS's temporary folder is a symlink (/var → /private/var).
        assert_eq!(
            Path::new(fx.read("pwd").trim()).canonicalize().unwrap(),
            fx.home().canonicalize().unwrap()
        );
        let seen: HashMap<String, String> = fx
            .read("env")
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let unreachable = "http://127.0.0.1:9";
        for (key, value) in [
            ("HTTPS_PROXY", unreachable),
            ("https_proxy", unreachable),
            ("HTTP_PROXY", unreachable),
            ("http_proxy", unreachable),
            ("NO_PROXY", ""),
            ("no_proxy", ""),
        ] {
            assert_eq!(seen.get(key).map(String::as_str), Some(value), "{key}");
        }
        for (key, value) in fx.env() {
            assert_eq!(seen.get(&key), Some(&value), "{key}");
        }
        // Nothing of the test's own environment, only what the shell adds itself.
        let given: HashSet<String> = fx.env().into_iter().map(|(k, _)| k).collect();
        for key in seen.keys() {
            let proxy = key.to_ascii_lowercase().ends_with("_proxy");
            assert!(
                given.contains(key)
                    || proxy
                    || ["PWD", "OLDPWD", "SHLVL", "_"].contains(&key.as_str()),
                "{key} leaked"
            );
        }
    }

    #[tokio::test]
    async fn the_list_is_cached_for_ten_minutes_and_kept_when_a_refresh_fails() {
        let fx = Fixture::new("cache");
        let bin = fx.claude(&print_init("echo run >> \"$OUT/runs\""));
        assert_eq!(fx.list(&bin, NAMES_TIMEOUT).await, from_claude());
        // Within the ten minutes Claude Code is not asked again, whatever it would say now.
        fx.claude("echo run >> \"$OUT/runs\"\necho garbage");
        assert_eq!(fx.list(&bin, NAMES_TIMEOUT).await, from_claude());
        assert_eq!(fx.read("runs").lines().count(), 1);
        // Past them a failed refresh keeps the last good list.
        let key = (fx.cfg(), bin.clone());
        with_listed(&key, |l| l.at = None);
        assert_eq!(fx.list(&bin, NAMES_TIMEOUT).await, from_claude());
        assert_eq!(fx.read("runs").lines().count(), 2);
        // A good refresh replaces it.
        fx.claude(
            r#"echo '{"type":"system","subtype":"init","slash_commands":["deploy"],"skills":[]}'"#,
        );
        with_listed(&key, |l| l.at = None);
        assert_eq!(
            fx.list(&bin, NAMES_TIMEOUT).await,
            vec![
                json!({ "name": "deploy", "description": "Deploys", "input_hint": "[environment]" })
            ]
        );
        // The cache is per config dir and binary.
        let other = Fixture::new("cache-other");
        assert_eq!(
            other.list(&bin, NAMES_TIMEOUT).await,
            vec![
                json!({ "name": "deploy", "description": "Deploys", "input_hint": "[environment]" })
            ]
        );
    }

    #[tokio::test]
    async fn calls_during_a_run_share_it() {
        let fx = Fixture::new("shared");
        let bin = fx.claude(&print_init("echo run >> \"$OUT/runs\"\nsleep 0.3"));
        let (a, b, c) = tokio::join!(
            fx.list(&bin, NAMES_TIMEOUT),
            fx.list(&bin, NAMES_TIMEOUT),
            fx.list(&bin, NAMES_TIMEOUT)
        );
        assert_eq!(fx.read("runs").lines().count(), 1);
        assert_eq!((a.clone(), b), (from_claude(), from_claude()));
        assert_eq!(c, a);
    }

    #[tokio::test]
    async fn a_dropped_run_lets_its_waiters_go() {
        let fx = Fixture::new("dropped");
        let bin = fx.claude("exec sleep 30");
        let first = fx.list(&bin, NAMES_TIMEOUT);
        let mut second = std::pin::pin!(fx.list(&bin, NAMES_TIMEOUT));
        // The first call starts the run, the second waits on it; then the first is dropped.
        tokio::select! {
            biased;
            _ = first => panic!("the run should not finish"),
            _ = &mut second => panic!("the second call should wait on the run"),
            _ = tokio::time::sleep(Duration::from_millis(300)) => {}
        }
        // The run ended without names, so the waiting call reads the disk.
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), second)
                .await
                .unwrap(),
            from_disk()
        );
    }

    /// The project's commands in `cwd`: `(name, description, hint)`.
    fn project(f: &Fixture, cwd: &Path) -> Vec<(String, String, String)> {
        project_commands(cwd, &f.cfg(), Some(&f.home()))
            .into_iter()
            .map(|c| {
                (
                    c.name,
                    c.meta.description.unwrap_or_default(),
                    c.meta.argument_hint.unwrap_or_default(),
                )
            })
            .collect()
    }

    fn names(f: &Fixture, cwd: &Path) -> Vec<String> {
        project(f, cwd).into_iter().map(|(name, ..)| name).collect()
    }

    // What Claude Code 2.1.358 lists in the same folders.
    #[test]
    fn a_projects_skills_and_commands_are_those_claude_code_reads() {
        let f = Fixture::new("project");
        let top = f.dir.0.join("top");
        let repo = top.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        write(
            &repo.join(".claude/skills/dir-name/SKILL.md"),
            "---\nname: other-name\ndescription: >-\n  Over two\n  lines\nargument-hint: <pr>\n---\n",
        );
        write(&repo.join(".claude/skills/bare/SKILL.md"), "just text\n");
        write(
            &repo.join(".claude/skills/hidden/SKILL.md"),
            "---\ndescription: x\nuser-invocable: false\n---\n",
        );
        write(&repo.join(".claude/skills/group/nested/SKILL.md"), "x");
        write(&repo.join(".claude/skills/a space/SKILL.md"), "x");
        write(
            &repo.join(".claude/commands/git/push.md"),
            "---\ndescription: Pushes\n---\n",
        );
        write(&repo.join(".claude/commands/notes.txt"), "x");
        write(&repo.join("sub/.claude/skills/near/SKILL.md"), "x");
        write(&repo.join("sub/deep/.claude/skills/below/SKILL.md"), "x");
        write(&top.join(".claude/skills/outside/SKILL.md"), "x");

        assert_eq!(
            project(&f, &repo),
            [
                ("bare", "", ""),
                ("dir-name", "Over two lines", "<pr>"),
                ("git:push", "Pushes", ""),
            ]
            .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        );
        assert_eq!(
            names(&f, &repo.join("sub")),
            ["near", "bare", "dir-name", "git:push"]
        );
        // Outside of a repository: every folder above, up to the home.
        assert_eq!(names(&f, &top), ["outside"]);
        assert!(names(&f, Path::new("repo")).is_empty());
        assert!(names(&f, &f.dir.0.join("gone")).is_empty());
    }

    #[test]
    fn the_persons_own_folder_is_not_a_project() {
        let f = Fixture::new("project-home");
        write(&f.home().join(".claude/skills/mine/SKILL.md"), "x");
        write(&f.home().join("app/.claude/skills/apps/SKILL.md"), "x");
        assert!(names(&f, &f.home()).is_empty());
        assert_eq!(names(&f, &f.home().join("app")), ["apps"]);
        // Nor where the home is not known.
        let config = f.home().join(".claude");
        let found = project_commands(&f.home().join("app"), &config, None);
        let found: Vec<_> = found.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(found, ["apps"]);
    }

    #[test]
    fn a_worktree_uses_the_main_checkouts_where_it_has_none() {
        let f = Fixture::new("project-worktree");
        let repo = f.dir.0.join("repo");
        let tree = f.dir.0.join("tree");
        fs::create_dir_all(repo.join(".git/worktrees/tree")).unwrap();
        write(&repo.join(".claude/skills/main-skill/SKILL.md"), "x");
        write(&repo.join(".claude/commands/main-command.md"), "x");
        let gitdir = repo.join(".git/worktrees/tree");
        write(
            &tree.join(".git"),
            &format!("gitdir: {}\n", gitdir.display()),
        );
        assert_eq!(names(&f, &tree), ["main-skill", "main-command"]);
        write(&tree.join(".claude/skills/own/SKILL.md"), "x");
        assert_eq!(names(&f, &tree), ["own", "main-command"]);

        // A submodule's `.git` is a file too, and its parent is another project.
        let sub = repo.join("sub");
        write(&sub.join(".git"), "gitdir: ../.git/modules/sub\n");
        assert!(names(&f, &sub).is_empty());
    }

    #[tokio::test]
    async fn the_projects_commands_come_first_and_each_name_once() {
        let f = Fixture::new("project-first");
        let bin = f.claude(&format!("echo '{INIT}'"));
        let repo = f.dir.0.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        for (name, text) in [
            ("qa", "---\ndescription: Tests the branch\n---\n"),
            ("untold", "x"),
            // The person's, Claude Code's own and one that is not for the Chat.
            ("alpha", "---\ndescription: The project's\n---\n"),
            ("context", "x"),
            ("model", "x"),
        ] {
            write(&repo.join(format!(".claude/skills/{name}/SKILL.md")), text);
        }
        write(&repo.join(".claude/commands/qa.md"), "x");
        let list = |cwd| {
            let (cfg, bin, env) = (f.cfg(), bin.clone(), f.env());
            async move {
                let out = command_list(&cfg, &bin, &env, cwd).await;
                out["commands"].as_array().unwrap().clone()
            }
        };
        let without = list(None).await;
        let with = list(Some(repo)).await;
        assert_eq!(
            with[..2],
            [
                json!({ "name": "qa", "description": "Tests the branch" }),
                json!({ "name": "untold", "description": "From this project" }),
            ]
        );
        assert_eq!(with[2..], without[..]);
    }

    #[test]
    fn command_list_can_run_on_any_thread() {
        fn send<T: Send>(_: &T) {}
        let env = Vec::new();
        send(&command_list(
            Path::new("/nonexistent"),
            Path::new("/nonexistent"),
            &env,
            None,
        ));
    }
}
