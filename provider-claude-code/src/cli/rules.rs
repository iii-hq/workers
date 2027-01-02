//! Permission rules (permission-requests D13–D15, contract §5, §7): the
//! ledger of the conversation rules the Chat allowed, re-armed after a
//! restart, a resume or a copy; the project rules saved in
//! `.claude/settings.local.json`; and `claude-code::permissions::list` and
//! `::remove`.
//!
//! A conversation rule is a Claude Code `session` rule: it lives in the
//! running session's memory only, and Claude Code has no call to drop one
//! from outside. So the ledger keeps what was allowed, keyed by the Chat
//! conversation (a resume with flags, a copy or an account move gives
//! Claude Code a new session id, the conversation keeps its own); a request
//! whose suggestions are exactly an active rule's entries, from the same
//! tool, is allowed at once with them again (an edit, inside the folders the
//! rule was approved for); and a removed rule is undone with every allow
//! (`removeRules`, `removeDirectories`; the default mode once), asked again
//! by the PreToolUse gate for every call it covers until then (also while
//! the worker is away, from [`gate_file`]), and dropped by restarting the
//! session at its first idle point. A removed rule that set a mode has the
//! next start pass the mode the remaining rules give (`Worker::restart_mode`):
//! Claude Code would resume in the mode it last ran in.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iii_sdk::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::cli::bg;
use crate::cli::js;
use crate::cli::labels::LabelCtx;
use crate::cli::permission::{self, Decision};
use crate::cli::util::{now_ms, random_hex};
use crate::cli::worker::Worker;

const ACTIVE: &str = "active";
const REMOVING: &str = "removing";

/// The rules of one conversation, or the records of one project folder.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Ledger {
    #[serde(default)]
    pub rules: Vec<Rule>,
}

fn active() -> String {
    ACTIVE.into()
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One rule the Chat allowed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub id: String,
    /// `session`, or `project` in a project's records.
    pub scope: String,
    /// The first `updatedPermissions` entry sent (contract §5).
    pub update: Value,
    /// Every entry sent, when there were more than one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updates: Vec<Value>,
    pub text: String,
    #[serde(default)]
    pub plain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub at_ms: u64,
    #[serde(default)]
    pub question_id: String,
    /// `active`, or `removing` until the session restarted without it.
    #[serde(default = "active")]
    pub state: String,
    /// The entries that undo it went out with an allow.
    #[serde(default, skip_serializing_if = "is_false")]
    pub undo_sent: bool,
    /// The tool whose request the person allowed it for (`Bash`, `Write`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    /// For an "all edits" rule: the folders, resolved, its edits were
    /// approved in (the project folder and the conversation's folders then,
    /// with the ones it added).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirs: Vec<String>,
    /// What it is about, when that is no permission: [`PEERS`]. Its `update`
    /// is then no permission entry, so nothing allows a call with it (this
    /// worker, or an older one that reads the ledger).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// The kind of the rule that delivers what other conversations of this
/// computer send (held-messages §3).
pub const PEERS: &str = "peer_messages";

impl Rule {
    pub fn entries(&self) -> Vec<Value> {
        if self.updates.is_empty() {
            vec![self.update.clone()]
        } else {
            self.updates.clone()
        }
    }

    fn canonical(&self) -> Vec<String> {
        canonical_set(&self.entries())
    }
}

/// `entries` as a set: canonical JSON (destination ignored), sorted, once each.
fn canonical_set(entries: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = entries.iter().map(permission::canonical).collect();
    out.sort();
    out.dedup();
    out
}

/// `<state>/rules/<sha256(conversation)>.json`: the whole id, hashed, so two
/// conversations (`work.one`, `work_one`) never share a ledger.
pub fn session_file(state: &Path, session_id: &str) -> PathBuf {
    let hash = hex(&Sha256::digest(session_id.as_bytes()));
    state.join("rules").join(format!("{hash}.json"))
}

/// Held from the read of a ledger, a project's records or a settings file
/// to the write of its new contents, so two changes made at once (a card's
/// rule and a removal) both stay. Never held across an await.
static RULES_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn rules_lock() -> std::sync::MutexGuard<'static, ()> {
    RULES_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

/// How many times a settings file changed by someone else (Claude Code, an
/// editor) while the worker wrote it is read and changed again.
pub(crate) const SETTINGS_TRIES: usize = 3;

/// `<state>/rules/projects/<sha256(folder)>.json`.
pub fn project_file(state: &Path, folder: &str) -> PathBuf {
    let hash = hex(&Sha256::digest(folder.as_bytes()));
    state
        .join("rules")
        .join("projects")
        .join(format!("{hash}.json"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha8(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))[..8].to_string()
}

/// The ledger at `path`, empty when there is none. One that cannot be read
/// or parsed is an error, never an empty one: written back, or read for the
/// gate, it would drop the rules it holds.
pub fn read_ledger(path: &Path) -> std::io::Result<Ledger> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Ledger::default()),
        Err(e) => Err(e),
    }
}

/// [`read_ledger`], empty on an error: for what only shows or re-arms
/// rules (an unreadable ledger then shows none, and every call asks).
pub fn load(path: &Path) -> Ledger {
    read_ledger(path).unwrap_or_default()
}

/// Writes `bytes` to `path` through a temporary file in the same folder,
/// synced and renamed over it, then syncs the folder: a reader sees the old
/// file or the new one, never half, also after a crash.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    replace_file(path, bytes, || true).map(|_| ())
}

/// [`write_atomic`], and `path` is then its owner's only, whatever its mode
/// was.
pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    replace(path, bytes, false, || true).map(|_| ())
}

/// A new temporary file `.<name>.<random>.tmp` in `dir`, created by this
/// call only and readable by its owner only, whatever the umask: what it
/// holds (a copy of private settings) is never readable by others.
fn create_temp(dir: &Path, name: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = dir.join(format!(".{name}.{}.tmp", random_hex(4)));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    Ok((tmp, file))
}

/// [`write_atomic`], when `unchanged()`, asked just before the rename, says
/// `path` still holds what the caller read: Ok(false), `path` untouched,
/// when it does not. The temporary file takes `path`'s mode before the
/// rename (a new file stays the owner's only). An error leaves `path` as it
/// was; once the rename happened the write counts, a failed folder sync
/// only logged.
pub(crate) fn replace_file(
    path: &Path,
    bytes: &[u8],
    unchanged: impl FnOnce() -> bool,
) -> std::io::Result<bool> {
    replace(path, bytes, true, unchanged)
}

fn replace(
    path: &Path,
    bytes: &[u8],
    keep_mode: bool,
    unchanged: impl FnOnce() -> bool,
) -> std::io::Result<bool> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    // Opened before anything changes: a folder that cannot be synced fails
    // the write instead of failing it after the new file is in place.
    let folder = std::fs::File::open(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (tmp, mut file) = create_temp(dir, &name)?;
    let written = (|| -> std::io::Result<bool> {
        file.write_all(bytes)?;
        if keep_mode && let Ok(meta) = std::fs::metadata(path) {
            file.set_permissions(meta.permissions())?;
        }
        file.sync_all()?;
        if !unchanged() {
            return Ok(false);
        }
        std::fs::rename(&tmp, path)?;
        Ok(true)
    })();
    if !matches!(written, Ok(true)) {
        let _ = std::fs::remove_file(&tmp);
    }
    let replaced = written?;
    if replaced && let Err(error) = folder.sync_all() {
        tracing::warn!(%error, folder = %dir.display(), "syncing the folder after replacing a file failed");
    }
    Ok(replaced)
}

/// Whether `path` holds `before` (None: no file).
pub(crate) fn holds(path: &Path, before: Option<&[u8]>) -> bool {
    match std::fs::read(path) {
        Ok(now) => before == Some(now.as_slice()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => before.is_none(),
        Err(_) => false,
    }
}

/// The file a write to the settings file `path` goes to: the target of a
/// symbolic link (followed to its end), so the link stays a link.
pub fn settings_target(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::read_link(&at) {
            Ok(target) => {
                at = at.parent().unwrap_or(Path::new("/")).join(target);
            }
            Err(_) => return at,
        }
    }
    at
}

pub fn save(path: &Path, ledger: &Ledger) -> std::io::Result<()> {
    if ledger.rules.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut bytes = serde_json::to_vec_pretty(ledger).unwrap_or_default();
    bytes.push(b'\n');
    write_atomic(path, &bytes)
}

/// The active conversation rule allowed for `tool` whose entries are
/// exactly what the request's session choice would send (canonical JSON,
/// destination ignored): the request is allowed with it. A request that
/// needs more than the rule (a folder besides the rule) or less asks.
pub fn rearm<'a>(ledger: &'a Ledger, tool: &str, suggestions: &[Value]) -> Option<&'a Rule> {
    let offered = canonical_set(&permission::session_entries(suggestions));
    if offered.is_empty() {
        return None;
    }
    ledger.rules.iter().find(|r| {
        r.scope == "session" && r.state == ACTIVE && r.tool == tool && r.canonical() == offered
    })
}

/// Claude Code's file-editing tools, which its "accept edits" mode covers.
pub const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

fn accepts_edits(entry: &Value) -> bool {
    entry["type"] == "setMode" && entry["mode"] == "acceptEdits"
}

/// The active conversation rule "Allow all edits" (accept edits, with the
/// folders it added), allowed for an edit, for an edit of `file` (resolved)
/// inside the folders it was approved in. Claude Code 2.1.346 restores the
/// mode's name on a resume but not what it allows, and then suggests
/// nothing for an edit (`permission_mode: acceptEdits`, no suggestions):
/// [`rearm`] alone would ask again. Any edit tool: the person allowed all
/// edits.
pub fn rearm_edits<'a>(ledger: &'a Ledger, tool: &str, file: Option<&Path>) -> Option<&'a Rule> {
    let file = file?;
    if !EDIT_TOOLS.contains(&tool) {
        return None;
    }
    ledger.rules.iter().find(|r| {
        let entries = r.entries();
        r.scope == "session"
            && r.state == ACTIVE
            && EDIT_TOOLS.contains(&r.tool.as_str())
            && entries.iter().any(accepts_edits)
            && entries
                .iter()
                .all(|e| accepts_edits(e) || e["type"] == "addDirectories")
            && r.dirs.iter().any(|d| file.starts_with(d))
    })
}

/// Adds `rule`, in place of one with the same entries and tool: an active
/// one, or one being removed (the person allowed it again: its removal no
/// longer stands, and its undo never goes out against the new allow).
pub fn record(ledger: &mut Ledger, rule: Rule) {
    let same = rule.canonical();
    ledger
        .rules
        .retain(|r| !(r.scope == rule.scope && r.tool == rule.tool && r.canonical() == same));
    ledger.rules.push(rule);
}

/// The file a call of `tool` names (`file_path`, `notebook_path`, `path`).
fn call_file(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|k| input[*k].as_str())
        .filter(|p| !p.trim().is_empty())
}

/// `path` resolved, relative to `cwd` unless absolute.
fn resolve_at(path: &str, cwd: &str) -> Option<PathBuf> {
    if path.starts_with('/') {
        permission::resolve(path)
    } else if !cwd.is_empty() {
        permission::resolve(&format!("{cwd}/{path}"))
    } else {
        None
    }
}

/// Whether the call of `tool` with `input` (in `cwd`) falls under the
/// `updatedPermissions` entry `entry`. Loose on purpose: the gate asking
/// once too often is safe, letting a removed rule allow is not.
pub fn covers(entry: &Value, tool: &str, input: &Value, cwd: &str) -> bool {
    // Claude Code judges a Monitor's command by the rules for Bash too.
    if tool == "Monitor" && covers(entry, "Bash", input, cwd) {
        return true;
    }
    match entry["type"].as_str() {
        Some("addRules") => entry["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|rule| rule_covers(rule, tool, input)),
        // Accept edits covers the edit tools and the shell (the mode also
        // approves "common file commands", which the worker cannot tell
        // from the others as Claude Code does); any other mode (an older
        // ledger's) everything.
        Some("setMode") => !accepts_edits(entry) || EDIT_TOOLS.contains(&tool) || tool == "Bash",
        Some("addDirectories") => {
            let dirs: Vec<String> = entry["directories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if let Some(file) = call_file(input) {
                let Some(file) = resolve_at(file, cwd) else {
                    return true;
                };
                return dirs
                    .iter()
                    .filter_map(|d| permission::resolve(d))
                    .any(|d| file.starts_with(d));
            }
            let command = input["command"].as_str().unwrap_or_default();
            dirs.iter()
                .any(|d| !d.is_empty() && command.contains(d.as_str()))
        }
        _ => false,
    }
}

/// Whether one rule (`{toolName, ruleContent?}`) covers the call.
fn rule_covers(rule: &Value, tool: &str, input: &Value) -> bool {
    let name = rule["toolName"].as_str().unwrap_or_default();
    let named = name == tool
        || (name.starts_with("mcp__")
            && (tool.starts_with(&format!("{}__", name.trim_end_matches("__*")))
                || (name.ends_with('*') && tool.starts_with(name.trim_end_matches('*')))));
    if !named {
        return false;
    }
    let content = rule["ruleContent"].as_str().unwrap_or_default().trim();
    if content.is_empty() || content == "*" {
        return true;
    }
    match tool {
        "Bash" => {
            let command = input["command"].as_str().unwrap_or_default();
            // `npm test *`, `npm test:*` and `npm *test*` read as prefixes.
            let prefix = content
                .find('*')
                .map(|at| content[..at].trim_end_matches([':', ' ']).trim());
            let segments = command
                .split(['\n', ';', '&', '|', '(', ')', '`'])
                .map(js::trim)
                .filter(|s| !s.is_empty());
            let mut segments = segments.peekable();
            if segments.peek().is_none() {
                return true;
            }
            segments.any(|segment| {
                // Without the `NAME=value` words before the command.
                let words: Vec<&str> = segment
                    .split_whitespace()
                    .skip_while(|w| {
                        w.split_once('=').is_some_and(|(n, _)| {
                            !n.is_empty()
                                && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        })
                    })
                    .collect();
                let segment = words.join(" ");
                match prefix {
                    Some(p) => segment.starts_with(p),
                    None => segment == content,
                }
            })
        }
        "WebFetch" => match content.strip_prefix("domain:") {
            Some(domain) => {
                let url = input["url"].as_str().unwrap_or_default();
                match crate::cli::labels::url::host_and_path(url) {
                    Some((host, _)) => {
                        let host = host.to_lowercase();
                        let domain = domain.to_lowercase();
                        host == domain || host.ends_with(&format!(".{domain}"))
                    }
                    None => true,
                }
            }
            None => true,
        },
        // Paths and anything else: every call of the tool.
        _ => true,
    }
}

/// The PreToolUse answer that makes Claude Code ask for the call: the
/// removed rule `text` would allow it.
pub fn gate_output(text: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "ask",
            "permissionDecisionReason": format!(
                "The rule {} was removed in the Chat; Claude Code asks again until it restarts.",
                crate::cli::labels::sanitize(text, false)
            ),
        },
    })
}

/// Beside the hook socket: the removed conversation rules Claude Code may
/// still hold, by Claude session id (`{"<uuid>": [{"text", "entries"}]}`),
/// for the gate while the worker does not answer (a restart, a crash).
pub fn gate_file(socket: &Path) -> PathBuf {
    socket.with_extension("removing.json")
}

/// The gate's answer from [`gate_file`]'s contents `removing` for the
/// PreToolUse `event`, when the worker does not answer: Claude Code asks for
/// a call a removed rule would still allow; None for every other call.
pub fn gate_offline(removing: &Value, event: &Value) -> Option<Value> {
    let tool = event["tool_name"]
        .as_str()
        .filter(|t| *t != "AskUserQuestion")?;
    let rules = removing[event["session_id"].as_str()?].as_array()?;
    let cwd = event["cwd"].as_str().unwrap_or_default();
    let input = &event["tool_input"];
    let rule = rules.iter().find(|r| {
        r["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| covers(e, tool, input, cwd))
    })?;
    Some(gate_output(rule["text"].as_str().unwrap_or_default()))
}

/// The entries that undo the removing rules, for an allow. A rule's
/// `removeRules` and `removeDirectories` go with every allow until the
/// session restarts: Claude Code may have taken an earlier allow from its
/// terminal instead of the hook, and removing what is not there changes
/// nothing. A mode's reversal goes once (`undo_sent`): sent again, it would
/// reset a mode chosen since.
pub fn take_undo(ledger: &mut Ledger) -> Vec<Value> {
    let mut out = Vec::new();
    for rule in ledger.rules.iter_mut().filter(|r| r.state == REMOVING) {
        let again = rule.undo_sent;
        out.extend(
            rule.entries()
                .iter()
                .filter(|e| !(again && e["type"] == "setMode"))
                .filter_map(permission::undo),
        );
        rule.undo_sent = true;
    }
    out
}

/// A settings file's rules: `(behavior, index, text)` in file order.
pub fn settings_rules(settings: &Value) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    for behavior in ["allow", "deny", "ask"] {
        for (i, rule) in settings["permissions"][behavior]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(text) = rule.as_str() {
                out.push((behavior.to_string(), i, text.to_string()));
            }
        }
    }
    out
}

/// A settings rule's id: `<prefix>_<behavior>:<index>:<sha8(text)>`, so a
/// file edited meanwhile makes a remove fail instead of removing another rule.
pub fn settings_id(prefix: &str, behavior: &str, index: usize, text: &str) -> String {
    format!("{prefix}_{behavior}:{index}:{}", sha8(text))
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Why a rule could not be removed.
#[derive(Debug, PartialEq)]
pub enum RemoveError {
    NotRemovable,
    RuleChanged,
    NotFound,
    Io(String),
}

impl RemoveError {
    pub fn into_error(self, id: &str) -> Error {
        let (code, message) = match self {
            Self::NotRemovable => (
                "not_removable",
                format!(
                    "The rule {id} is read-only here: the team's and the global rules are changed where they live."
                ),
            ),
            Self::RuleChanged => (
                "rule_changed",
                format!("The rule {id} changed since the list was read; read it again."),
            ),
            Self::NotFound => ("not_found", format!("No rule {id} in this conversation.")),
            Self::Io(e) => (
                "invocation_failed",
                format!("The settings file could not be written: {e}"),
            ),
        };
        Error::Remote {
            code: code.into(),
            message,
            stacktrace: None,
        }
    }
}

/// `not_found` for a conversation the worker doesn't know (the rules list or
/// a remove for a session id that isn't one of its conversations).
pub(crate) fn unknown_conversation(session_id: &str) -> Error {
    Error::Remote {
        code: "not_found".into(),
        message: format!("No conversation {session_id} on this engine."),
        stacktrace: None,
    }
}

/// `value` as a settings file holds it: pretty, ending with a line break.
pub(crate) fn json_file(value: &Value) -> serde_json::Result<Vec<u8>> {
    let mut out = serde_json::to_vec_pretty(value)?;
    out.push(b'\n');
    Ok(out)
}

/// A rule removed from a settings file.
#[derive(Debug, PartialEq)]
pub struct Removed {
    pub text: String,
    /// The file still allows the same text (the removed rule was a deny or
    /// an ask, or the allow was listed twice): its who and when stay.
    pub allowed: bool,
}

/// Removes the rule `id` (`l_<behavior>:<index>:<sha8>`) from the settings
/// file `path`, keeping every other key. A file someone else changed while
/// the worker wrote it is read again (the rule moved: `rule_changed`).
pub fn remove_settings_rule(path: &Path, id: &str) -> Result<Removed, RemoveError> {
    let rest = id.strip_prefix("l_").ok_or(RemoveError::NotFound)?;
    let mut parts = rest.splitn(3, ':');
    let (Some(behavior), Some(index), Some(hash)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(RemoveError::NotFound);
    };
    // Only the permission lists: an id never reaches another key.
    if !["allow", "deny", "ask"].contains(&behavior) {
        return Err(RemoveError::NotRemovable);
    }
    let index: usize = index.parse().map_err(|_| RemoveError::NotFound)?;
    let path = &settings_target(path);
    let _lock = rules_lock();
    for _ in 0..SETTINGS_TRIES {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(RemoveError::RuleChanged);
            }
            Err(e) => return Err(RemoveError::Io(e.to_string())),
        };
        let mut settings: Value =
            serde_json::from_slice(&bytes).map_err(|_| RemoveError::RuleChanged)?;
        let list = settings["permissions"][behavior]
            .as_array_mut()
            .ok_or(RemoveError::RuleChanged)?;
        let text = list
            .get(index)
            .and_then(Value::as_str)
            .filter(|t| sha8(t) == hash)
            .map(str::to_string)
            .ok_or(RemoveError::RuleChanged)?;
        list.remove(index);
        let allowed = settings["permissions"]["allow"]
            .as_array()
            .is_some_and(|l| l.iter().any(|r| r.as_str() == Some(text.as_str())));
        let out = json_file(&settings).map_err(|e| RemoveError::Io(e.to_string()))?;
        match replace_file(path, &out, || holds(path, Some(&bytes))) {
            Ok(true) => return Ok(Removed { text, allowed }),
            Ok(false) => continue,
            Err(e) => return Err(RemoveError::Io(e.to_string())),
        }
    }
    Err(RemoveError::RuleChanged)
}

/// Adds the rules of the `addRules` entries `updates` to the settings file
/// `path` (through a symbolic link to its target), each under its
/// behaviour once, keeping every other key; answers the rules added. A
/// file someone else changed while the worker wrote it is read again.
pub fn add_settings_rules(path: &Path, updates: &[Value]) -> Result<Vec<String>, String> {
    let path = &settings_target(path);
    let _lock = rules_lock();
    for _ in 0..SETTINGS_TRIES {
        let before = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        let mut settings: Value = match &before {
            Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => json!({}),
            Some(bytes) => serde_json::from_slice(bytes)
                .map_err(|e| format!("{} is not JSON: {e}", path.display()))?,
            None => json!({}),
        };
        if !settings.is_object() {
            return Err(format!("{} is not a JSON object", path.display()));
        }
        let mut added = Vec::new();
        for update in updates.iter().filter(|u| u["type"] == "addRules") {
            let behavior = update["behavior"].as_str().unwrap_or("allow");
            if !["allow", "deny", "ask"].contains(&behavior) {
                continue;
            }
            if !settings["permissions"].is_object() {
                settings["permissions"] = json!({});
            }
            if !settings["permissions"][behavior].is_array() {
                settings["permissions"][behavior] = json!([]);
            }
            let list = settings["permissions"][behavior].as_array_mut().unwrap();
            for text in rule_texts(update) {
                if !list.iter().any(|r| r.as_str() == Some(text.as_str())) {
                    list.push(json!(text));
                    added.push(text);
                }
            }
        }
        if added.is_empty() {
            return Ok(added);
        }
        let out = json_file(&settings).map_err(|e| e.to_string())?;
        match replace_file(path, &out, || holds(path, before.as_deref())) {
            Ok(true) => return Ok(added),
            Ok(false) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!(
        "{} kept changing while it was written",
        path.display()
    ))
}

/// The rule texts an `addRules` entry holds.
fn rule_texts(update: &Value) -> Vec<String> {
    update["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let tool = r["toolName"].as_str().unwrap_or_default();
            match r["ruleContent"].as_str().filter(|c| !c.is_empty()) {
                Some(content) => format!("{tool}({content})"),
                None => tool.to_string(),
            }
        })
        .collect()
}

/// The permission mode a conversation's rules and settings give, as Claude
/// Code's settings name it: an active conversation rule's mode, else
/// `--permission-mode` in `claude_args`, else the first `defaultMode` of
/// `files` (the folder's `.claude/settings.local.json`,
/// `.claude/settings.json`, then the account folder's `settings.json`),
/// else `auto`: background sessions start in auto unless told otherwise.
fn rules_mode(ledger: &Ledger, claude_args: &[String], files: &[Option<Value>]) -> String {
    ledger
        .rules
        .iter()
        .filter(|r| r.state == ACTIVE)
        .flat_map(|r| r.entries())
        .find(|e| e["type"] == "setMode")
        .and_then(|e| e["mode"].as_str().map(str::to_string))
        .or_else(|| args_mode(claude_args))
        .or_else(|| {
            files
                .iter()
                .flatten()
                .find_map(|f| f["permissions"]["defaultMode"].as_str().map(str::to_string))
        })
        .unwrap_or_else(|| "auto".into())
}

/// The settings files whose `defaultMode` counts for a conversation in
/// `cwd` run from `config`'s folder, in the order [`rules_mode`] reads them.
pub(crate) fn settings_files(cwd: &str, config: &crate::cli::config::Config) -> [PathBuf; 3] {
    [
        Path::new(cwd).join(".claude/settings.local.json"),
        Path::new(cwd).join(".claude/settings.json"),
        config.config_dir.join("settings.json"),
    ]
}

/// Whether a conversation rule's entries set a permission mode.
fn sets_mode(rule: &Rule) -> bool {
    rule.entries().iter().any(|e| e["type"] == "setMode")
}

/// `--permission-mode <m>` in Claude Code's arguments, as a settings mode.
fn args_mode(args: &[String]) -> Option<String> {
    let at = args.iter().position(|a| a == "--permission-mode")?;
    let mode = args.get(at + 1)?;
    Some(if mode == "manual" {
        "default".into()
    } else {
        mode.clone()
    })
}

impl Worker {
    /// The conversation whose rules `id` follows (a sub-agent's are its parent's).
    pub(crate) fn rules_owner(&self, id: &str) -> Option<String> {
        self.with(id, |s| {
            s.parent.clone().unwrap_or_else(|| s.session_id.clone())
        })
    }

    /// The `--permission-mode` value the start after a removed mode rule
    /// passes (`Launch::mode_reset`), so that Claude Code runs in the mode
    /// the conversation's remaining rules and settings give ([`rules_mode`],
    /// as the rules screen shows it). Claude Code 2.1.348 resumes a session
    /// in the mode it last ran in: from its daemon's saved flags (a mode
    /// changed while it runs goes there as `--permission-mode`), and, once
    /// the daemon forgot it, from its transcript; a `--permission-mode` on
    /// the resume wins over both. None when nothing is to be added:
    /// `harness.claude_args` name a mode already (they are in the flags),
    /// or the settings ask for bypass (left to them and to the skip flag),
    /// or a mode Claude Code would not take.
    pub fn restart_mode(&self, id: &str) -> Option<String> {
        if args_mode(&self.config.claude_args).is_some() {
            return None;
        }
        let owner = self.rules_owner(id)?;
        let (cwd, folder, delegated) = self.with(&owner, |s| {
            (s.cwd.clone(), s.config_dir.clone(), s.delegated)
        })?;
        let config = self.config.on(folder.as_deref());
        let files: Vec<Option<Value>> = settings_files(&cwd, &config)
            .iter()
            .map(|p| read_json(p))
            .collect();
        let (_, ledger) = self.session_ledger(&owner);
        let mode = crate::cli::delegated::shown_mode(delegated, rules_mode(&ledger, &[], &files));
        match mode.as_str() {
            "default" | "manual" => Some("manual".into()),
            "acceptEdits" | "auto" | "dontAsk" | "plan" => Some(mode),
            _ => None,
        }
    }

    fn session_ledger(&self, id: &str) -> (PathBuf, Ledger) {
        let path = session_file(&self.config.state_dir, id);
        let ledger = load(&path);
        (path, ledger)
    }

    /// [`Self::session_ledger`] for what writes it or gates with it: an
    /// error when it cannot be read ([`read_ledger`]).
    fn ledger_of(&self, id: &str) -> std::io::Result<(PathBuf, Ledger)> {
        let path = session_file(&self.config.state_dir, id);
        let ledger = read_ledger(&path)?;
        Ok((path, ledger))
    }

    /// Before a card: the active conversation rule allowed for this tool
    /// with exactly this request's suggestions, or the "all edits" rule for
    /// an edit of `file` inside its folders (D13's re-arm), as the entries
    /// to allow it with.
    pub fn rearm_rule(
        &self,
        id: &str,
        suggestions: &[Value],
        tool: &str,
        file: Option<&str>,
    ) -> Option<(String, Vec<Value>)> {
        let owner = self.rules_owner(id)?;
        let (_, ledger) = self.session_ledger(&owner);
        let cwd = self.with(id, |s| s.cwd.clone()).unwrap_or_default();
        let file = file.and_then(|f| resolve_at(f, &cwd));
        let rule = rearm(&ledger, tool, suggestions)
            .or_else(|| rearm_edits(&ledger, tool, file.as_deref()))?;
        let entries = rule
            .entries()
            .iter()
            .map(|e| permission::with_destination(e, "session"))
            .collect();
        Some((rule.text.clone(), entries))
    }

    /// The entries that undo the conversation's removed rules, sent with
    /// this allow (D13, [`take_undo`]).
    pub fn undo_entries(&self, id: &str) -> Vec<Value> {
        let Some(owner) = self.rules_owner(id) else {
            return Vec::new();
        };
        let _lock = rules_lock();
        let (path, mut ledger) = match self.ledger_of(&owner) {
            Ok(read) => read,
            Err(error) => {
                tracing::warn!(%error, "the permission rules could not be read; no undo goes");
                return Vec::new();
            }
        };
        let before = ledger.clone();
        let mut out = take_undo(&mut ledger);
        if ledger != before
            && let Err(error) = save(&path, &ledger)
        {
            tracing::warn!(%error, "saving the permission rules failed");
            // A mode's reversal goes once: unrecorded, the next allow would
            // send it again over a mode chosen since. The rest repeats safely.
            out.retain(|e| e["type"] != "setMode");
        }
        out
    }

    /// Writes [`gate_file`] from the ledgers: the removing rules of every
    /// conversation with a Claude session; no file when there are none, and
    /// none written when it holds that already. A Claude session this
    /// worker does not know (its state lost in a restart) keeps what the
    /// file said of it: the gate has nothing else to ask from.
    pub fn write_gate_file(&self) -> std::io::Result<()> {
        let (sessions, known): (Vec<(String, String)>, Vec<String>) = {
            let w = self.world();
            let sessions = w
                .sessions
                .values()
                .filter(|s| s.parent.is_none())
                .filter_map(|s| Some((s.session_id.clone(), s.claude_session_id.clone()?)))
                .collect();
            let known = w
                .sessions
                .values()
                .filter_map(|s| s.claude_session_id.clone())
                .collect();
            (sessions, known)
        };
        let path = gate_file(&self.config.hook_socket());
        // From the ledgers' read to the file's write: a snapshot read before
        // a removal is never written after it.
        let _lock = rules_lock();
        // A file that cannot be read is not an empty one: replacing it would
        // drop the removed rules it keeps for other sessions.
        let mut removing = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(saved)) => saved,
                _ => {
                    let error = std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "the file holds no removed rules it can read",
                    );
                    tracing::warn!(%error, "the gate's removed rules are left as they are");
                    return Err(error);
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(error) => {
                tracing::warn!(%error, "the gate's removed rules could not be read; left as they are");
                return Err(error);
            }
        };
        let saved = removing.clone();
        removing.retain(|claude, _| !known.contains(claude));
        for (id, claude) in sessions {
            let ledger = match self.ledger_of(&id) {
                Ok((_, ledger)) => ledger,
                Err(error) => {
                    // What the file said of it stays: the gate asks from it.
                    tracing::warn!(%error, session = %id, "the permission rules could not be read; the gate keeps what it had");
                    if let Some(kept) = saved.get(&claude) {
                        removing.insert(claude, kept.clone());
                    }
                    continue;
                }
            };
            let rules: Vec<Value> = ledger
                .rules
                .iter()
                .filter(|r| r.scope == "session" && r.state == REMOVING)
                .map(|r| json!({ "text": r.text, "entries": r.entries() }))
                .collect();
            if !rules.is_empty() {
                removing.insert(claude, Value::Array(rules));
            }
        }
        let written = if removing.is_empty() {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            match json_file(&Value::Object(removing)) {
                Ok(bytes) if std::fs::read(&path).ok().as_deref() == Some(bytes.as_slice()) => {
                    Ok(())
                }
                Ok(bytes) => write_atomic(&path, &bytes),
                Err(e) => Err(e.into()),
            }
        };
        if let Err(error) = &written {
            tracing::warn!(%error, "writing the gate's removed rules failed");
        }
        written
    }

    /// The gate for a Claude session no conversation has: what
    /// [`gate_file`] says of it, as while the worker is away, when the file
    /// names it (Some: the answer); None when it does not.
    ///
    /// A file there that cannot be read may name it: Some, an ask for every
    /// call (what it held is not known), so no copy takes the session.
    pub fn gate_saved(&self, event: &Value) -> Option<Option<Value>> {
        let unreadable = |error: &dyn std::fmt::Display| {
            tracing::warn!(%error, "the gate's file could not be read; Claude Code asks");
            let asks = event["tool_name"]
                .as_str()
                .is_some_and(|t| t != "AskUserQuestion");
            Some(asks.then(|| gate_output("(the gate's file could not be read)")))
        };
        let bytes = match std::fs::read(gate_file(&self.config.hook_socket())) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => return unreadable(&error),
        };
        let saved = match serde_json::from_slice::<Value>(&bytes) {
            Ok(saved) if saved.is_object() => saved,
            Ok(_) => return unreadable(&"not a JSON object"),
            Err(error) => return unreadable(&error),
        };
        saved.get(event["session_id"].as_str()?)?;
        Some(gate_offline(&saved, event))
    }

    /// The PreToolUse gate (`hook --gate`): Claude Code asks for a call a
    /// conversation rule the person removed would still allow (it keeps the
    /// rule in memory until the session restarts); None for every other
    /// call, at once.
    pub fn gate(&self, id: &str, event: &Value) -> Option<Value> {
        let tool = event["tool_name"].as_str()?;
        // Stopped while a held message's dialog kept Escape from it. A call
        // known to be another turn's is not refused.
        let stopped = self.with(id, |s| {
            let owed = s.stop_owed.as_ref();
            owed.is_some_and(|owed| owed.is_for(event) != Some(false))
        });
        if stopped == Some(true) {
            tracing::info!(session = %id, %tool, "Claude stops at this call: the turn was stopped");
            // The turn ends after this call, which would run first.
            let why = "Stopped from the Chat.";
            return Some(json!({
                "continue": false,
                "stopReason": why,
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": why,
                },
            }));
        }
        if tool == "AskUserQuestion" {
            return None;
        }
        let owner = self.rules_owner(id)?;
        let ledger = match self.ledger_of(&owner) {
            Ok((_, ledger)) => ledger,
            Err(error) => {
                // Asks for what the gate's file says was removed.
                tracing::warn!(%error, session = %owner, "the permission rules could not be read; the gate asks from its file");
                return self.gate_saved(event).flatten();
            }
        };
        let removing: Vec<&Rule> = ledger
            .rules
            .iter()
            .filter(|r| r.scope == "session" && r.state == REMOVING)
            .collect();
        if removing.is_empty() {
            return None;
        }
        let cwd = event["cwd"]
            .as_str()
            .map(str::to_string)
            .or_else(|| self.with(id, |s| s.cwd.clone()))
            .unwrap_or_default();
        let input = &event["tool_input"];
        let rule = removing
            .into_iter()
            .find(|r| r.entries().iter().any(|e| covers(e, tool, input, &cwd)))?;
        tracing::info!(session = %owner, %tool, rule = %rule.text, "a removed conversation rule would allow this call: Claude Code asks");
        Some(gate_output(&rule.text))
    }

    /// A project Always choice Claude Code did not take from its hook (the
    /// terminal's Yes allows once): its rules written into the project's
    /// `.claude/settings.local.json` by the worker. Answers the rules added.
    pub fn save_project_rules(&self, id: &str, updates: &[Value]) -> Result<Vec<String>, String> {
        let owner = self
            .rules_owner(id)
            .ok_or_else(|| "the conversation is gone".to_string())?;
        let cwd = self.with(&owner, |s| s.cwd.clone()).unwrap_or_default();
        if cwd.is_empty() {
            return Err("the conversation has no folder".into());
        }
        let added = add_settings_rules(
            &Path::new(&cwd).join(".claude/settings.local.json"),
            updates,
        )?;
        tracing::info!(session = %owner, rules = ?added, "saved a project permission rule Claude Code did not take from its hook");
        Ok(added)
    }

    /// Records an Always choice for a request of `tool`: a conversation
    /// rule in the ledger (with the tool and, for "all edits", the folders
    /// approved), a project rule's who and when beside its settings file.
    pub fn record_rule(
        &self,
        id: &str,
        decision: &Decision,
        by: Option<&str>,
        question: &str,
        tool: &str,
    ) {
        let Decision::Always {
            scope,
            updates,
            text,
            plain,
            ..
        } = decision
        else {
            return;
        };
        let Some(owner) = self.rules_owner(id) else {
            return;
        };
        let now = now_ms();
        let saved = if scope == "project" {
            let cwd = self.with(&owner, |s| s.cwd.clone()).unwrap_or_default();
            let path = project_file(&self.config.state_dir, &cwd);
            let _lock = rules_lock();
            match read_ledger(&path) {
                Ok(mut ledger) => {
                    for update in updates {
                        for text in rule_texts(update) {
                            ledger.rules.retain(|r| r.text != text);
                            ledger.rules.push(Rule {
                                id: format!("p_{}", random_hex(4)),
                                scope: "project".into(),
                                update: update.clone(),
                                updates: Vec::new(),
                                text,
                                plain: String::new(),
                                by: by.map(str::to_string),
                                at_ms: now,
                                question_id: question.to_string(),
                                state: ACTIVE.into(),
                                undo_sent: false,
                                tool: tool.to_string(),
                                dirs: Vec::new(),
                                kind: None,
                            });
                        }
                    }
                    save(&path, &ledger)
                }
                Err(error) => Err(error),
            }
        } else {
            let dirs = if updates.iter().any(accepts_edits) {
                let mut place = self.place(id);
                place.dirs.extend(
                    updates
                        .iter()
                        .filter(|u| u["type"] == "addDirectories")
                        .flat_map(|u| u["directories"].as_array().cloned().unwrap_or_default())
                        .filter_map(|d| d.as_str().map(str::to_string)),
                );
                let mut dirs: Vec<String> = place
                    .resolved_dirs()
                    .iter()
                    .map(|d| d.to_string_lossy().into_owned())
                    .collect();
                dirs.sort();
                dirs.dedup();
                dirs
            } else {
                Vec::new()
            };
            let _lock = rules_lock();
            match self.ledger_of(&owner) {
                Ok((path, mut ledger)) => {
                    record(
                        &mut ledger,
                        Rule {
                            id: format!("r_{}", random_hex(4)),
                            scope: "session".into(),
                            update: updates.first().cloned().unwrap_or_default(),
                            updates: if updates.len() > 1 {
                                updates.clone()
                            } else {
                                Vec::new()
                            },
                            text: text.clone(),
                            plain: plain.clone(),
                            by: by.map(str::to_string),
                            at_ms: now,
                            question_id: question.to_string(),
                            state: ACTIVE.into(),
                            undo_sent: false,
                            tool: tool.to_string(),
                            dirs,
                            kind: None,
                        },
                    );
                    save(&path, &ledger)
                }
                Err(error) => Err(error),
            }
        };
        if let Err(error) = saved {
            tracing::warn!(%error, "saving the permission rules failed");
        }
    }

    /// Whether the conversation keeps an active rule allowed for `tool`
    /// with exactly `updates` (an Always the worker recorded).
    pub fn rule_kept(&self, id: &str, updates: &[Value], tool: &str) -> bool {
        let Some(owner) = self.rules_owner(id) else {
            return false;
        };
        let same = canonical_set(updates);
        self.session_ledger(&owner).1.rules.iter().any(|r| {
            r.scope == "session" && r.state == ACTIVE && r.tool == tool && r.canonical() == same
        })
    }

    /// The conversation's added folders (its session rules), for `outside`.
    pub fn added_dirs(&self, id: &str) -> Vec<String> {
        let Some(owner) = self.rules_owner(id) else {
            return Vec::new();
        };
        let (_, ledger) = self.session_ledger(&owner);
        ledger
            .rules
            .iter()
            .filter(|r| r.state == ACTIVE)
            .flat_map(|r| r.entries())
            .filter(|e| e["type"] == "addDirectories")
            .flat_map(|e| e["directories"].as_array().cloned().unwrap_or_default())
            .filter_map(|d| d.as_str().map(str::to_string))
            .collect()
    }

    /// Keeps "Always deliver in this conversation" (held-messages §3), once.
    pub(crate) fn record_peers_rule(
        &self,
        id: &str,
        by: Option<&str>,
        question: &str,
    ) -> Result<(), String> {
        let failed = |error: std::io::Error| {
            tracing::warn!(%error, session = %id, "the rule for messages from other conversations could not be kept");
            format!("the rule could not be saved: {error}")
        };
        let _lock = rules_lock();
        let (path, mut ledger) = self.ledger_of(id).map_err(failed)?;
        record(
            &mut ledger,
            Rule {
                id: format!("r_{}", random_hex(4)),
                scope: "session".into(),
                update: json!({ "type": "peerMessages" }),
                updates: Vec::new(),
                text: "Messages from other conversations".into(),
                plain: "Delivered without your review".into(),
                by: by.map(str::to_string),
                at_ms: now_ms(),
                question_id: question.to_string(),
                state: ACTIVE.into(),
                undo_sent: false,
                tool: String::new(),
                dirs: Vec::new(),
                kind: Some(PEERS.into()),
            },
        );
        save(&path, &ledger).map_err(failed)
    }

    /// Whether the conversation takes what other conversations of this
    /// computer send without the person's review.
    pub(crate) fn peers_ruled(&self, id: &str) -> bool {
        let (_, ledger) = self.session_ledger(id);
        ledger
            .rules
            .iter()
            .any(|r| r.kind.as_deref() == Some(PEERS) && r.state == ACTIVE)
    }

    /// The conversation's own allow rules in force, as a settings file
    /// writes them.
    pub(crate) fn conversation_rules(&self, id: &str) -> Vec<String> {
        let (_, ledger) = self.session_ledger(id);
        let entries = ledger
            .rules
            .iter()
            .filter(|rule| rule.state == ACTIVE && rule.kind.is_none())
            .flat_map(Rule::entries)
            .filter(|entry| entry["type"] == "addRules" && entry["behavior"] == "allow");
        entries
            .flat_map(|entry| entry["rules"].as_array().cloned().unwrap_or_default())
            .filter_map(|rule| {
                let tool = rule["toolName"].as_str()?;
                Some(match rule["ruleContent"].as_str() {
                    Some(content) => format!("{tool}({content})"),
                    None => tool.to_string(),
                })
            })
            .collect()
    }

    /// The mode the conversation's rules and settings give ([`rules_mode`]).
    pub(crate) fn mode_of(&self, id: &str) -> String {
        let (cwd, folder) = self
            .with(id, |s| (s.cwd.clone(), s.config_dir.clone()))
            .unwrap_or_default();
        let config = self.config.on(folder.as_deref());
        let files = settings_files(&cwd, &config).map(|path| read_json(&path));
        let (_, ledger) = self.session_ledger(id);
        rules_mode(&ledger, &self.mode_args(id), &files)
    }

    /// The arguments that say the permission mode of the conversation `id`:
    /// `harness.claude_args`, those of one with limits (`limited.rs`) or that was
    /// handed over (`handed_over.rs`), or the mode picked in its chat, as its
    /// Claude Code started in it (`chat_mode.rs`).
    fn mode_args(&self, id: &str) -> Vec<String> {
        let args = &self.config.claude_args;
        let (follows, limited, picked, cwd, folder) = self
            .with(id, |s| {
                let picked = s.launch.as_ref().and_then(|l| l.mode);
                let follows = s.follows.is_some();
                let folder = s.config_dir.clone();
                (follows, s.limited, picked, s.cwd.clone(), folder)
            })
            .unwrap_or_default();
        if follows {
            return crate::cli::delegated::asking_args(args);
        }
        if limited {
            return crate::cli::delegated::limited_args(args);
        }
        match picked.filter(|_| !crate::cli::chat_mode::in_args(args)) {
            Some(mode) => {
                let config = self.config.on(folder.as_deref());
                let own = crate::cli::delegated::settings_mode(&config, Path::new(&cwd));
                mode.flags(own.as_deref()).into()
            }
            None => args.clone(),
        }
    }

    /// `claude-code::permissions::list`.
    pub fn permissions_list(&self, session_id: &str) -> Result<Value, Error> {
        let owner = self
            .rules_owner(session_id)
            .ok_or_else(|| unknown_conversation(session_id))?;
        let (cwd, title, folder) = self
            .with(&owner, |s| {
                (s.cwd.clone(), s.title.clone(), s.config_dir.clone())
            })
            .unwrap_or_default();
        let config = self.config.on(folder.as_deref());
        let ctx = LabelCtx {
            cwd: Some(cwd.clone()).filter(|c| !c.is_empty()),
            home: crate::cli::config::home_dir().map(|h| h.to_string_lossy().into_owned()),
        };
        let project = crate::cli::labels::basename(&cwd).to_string();
        let (_, ledger) = self.session_ledger(&owner);
        let session_rules: Vec<Value> = ledger
            .rules
            .iter()
            .map(|r| {
                let mut row = json!({
                    "id": r.id, "text": r.text, "plain": r.plain, "behavior": "allow",
                    "state": r.state, "by": r.by, "at_ms": r.at_ms,
                });
                if let Some(kind) = &r.kind {
                    row["kind"] = json!(kind);
                }
                row
            })
            .collect();
        let records = load(&project_file(&self.config.state_dir, &cwd));
        let [local_path, team_path, global_path] = settings_files(&cwd, &config);
        let files: Vec<Option<Value>> = [&local_path, &team_path, &global_path]
            .iter()
            .map(|p| read_json(p))
            .collect();
        let rows = |settings: &Option<Value>, prefix: &str, with_records: bool| -> Vec<Value> {
            let Some(settings) = settings else {
                return Vec::new();
            };
            settings_rules(settings)
                .into_iter()
                .map(|(behavior, i, text)| {
                    let mut row = json!({
                        "id": settings_id(prefix, &behavior, i, &text),
                        "text": text,
                        "plain": rule_plain(&text, &ctx),
                        "behavior": behavior,
                    });
                    if with_records {
                        match records
                            .rules
                            .iter()
                            .find(|r| r.text == text && behavior == "allow")
                        {
                            Some(r) => {
                                row["by"] = json!(r.by);
                                row["at_ms"] = json!(r.at_ms);
                            }
                            None => row["outside_app"] = json!(true),
                        }
                    }
                    row
                })
                .collect()
        };
        let conversation = title.unwrap_or_else(|| "This conversation".into());
        let groups = json!([
            {
                "where": "session", "title": "This conversation",
                "subtitle": format!("{conversation} · in Claude Code's memory until it ends"),
                "removable": true, "rules": session_rules,
            },
            {
                "where": "local", "title": "This project · this machine",
                "subtitle": format!("{project} · .claude/settings.local.json"),
                "file": local_path.to_string_lossy(), "removable": true,
                "rules": rows(&files[0], "l", true),
            },
            {
                "where": "team", "title": "Project · team",
                "subtitle": format!("{project} · .claude/settings.json, shared through git"),
                "file": team_path.to_string_lossy(), "removable": false,
                "rules": rows(&files[1], "t", false),
            },
            {
                "where": "global", "title": "All projects · global",
                "subtitle": format!("{} on this machine", home_path(&global_path, std::env::var_os("HOME").as_deref())),
                "file": global_path.to_string_lossy(), "removable": false,
                "rules": rows(&files[2], "g", false),
            },
        ]);
        let mode = rules_mode(&ledger, &self.mode_args(&owner), &files);
        // An agent's sub-agent never runs in bypassPermissions (`delegated.rs`).
        let (delegated, launch) = self
            .with(&owner, |s| (s.delegated, s.launch.clone()))
            .unwrap_or_default();
        // Started with --dangerously-skip-permissions (the Chat's skip
        // setting, or `harness.claude_args`), as its start recorded it or,
        // for one started before the setting, as its transcript said once
        // read (`settle_skip_seen`, before this list): nothing is asked
        // (D9). What cannot be proven is not shown.
        let mode = if crate::cli::skip::runs_skipping(launch.as_ref(), delegated) {
            "bypassPermissions".to_string()
        } else {
            mode
        };
        let mode = crate::cli::delegated::shown_mode(delegated, mode);
        let mut directories = self.added_dirs(&owner);
        for file in files.iter().flatten() {
            for dir in file["permissions"]["additionalDirectories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !directories.iter().any(|d| d == dir) {
                    directories.push(dir.to_string());
                }
            }
        }
        // D115: every text the rules screen shows (rule texts and their
        // plain readings, titles, subtitles, folders) goes out without
        // controls, bidi or zero-width characters; ids carry no free text.
        let mut out = json!({ "groups": groups, "mode": mode, "directories": directories });
        crate::cli::labels::sanitize_value(&mut out, false);
        Ok(out)
    }

    /// `claude-code::permissions::remove`.
    pub async fn permissions_remove(
        self: &Arc<Self>,
        session_id: &str,
        id: &str,
    ) -> Result<Value, Error> {
        let owner = self
            .rules_owner(session_id)
            .ok_or_else(|| unknown_conversation(session_id))?;
        if id.starts_with("t_") || id.starts_with("g_") {
            return Err(RemoveError::NotRemovable.into_error(id));
        }
        if id.starts_with("l_") {
            let cwd = self.with(&owner, |s| s.cwd.clone()).unwrap_or_default();
            let path = Path::new(&cwd).join(".claude/settings.local.json");
            let removed = remove_settings_rule(&path, id).map_err(|e| e.into_error(id))?;
            // The who and when of an allow rule go with the last allow of
            // its text, never with a deny or an ask of the same text.
            if !removed.allowed {
                let _lock = rules_lock();
                let records_path = project_file(&self.config.state_dir, &cwd);
                let mut records = load(&records_path);
                let before = records.rules.len();
                records.rules.retain(|r| r.text != removed.text);
                if records.rules.len() != before
                    && let Err(error) = save(&records_path, &records)
                {
                    tracing::warn!(%error, "saving the project's permission records failed");
                }
            }
            tracing::info!(session = %owner, rule = %removed.text, "removed a project permission rule");
            return Ok(json!({ "removed": true, "state": "removed" }));
        }
        // Removing before the daemon is asked whether Claude Code runs: from
        // here on the rule is never armed again (a turn that starts during the
        // wait, a new session), and the gate asks for every call it covers.
        {
            let _lock = rules_lock();
            let (path, mut ledger) = self
                .ledger_of(&owner)
                .map_err(|e| RemoveError::Io(e.to_string()).into_error(id))?;
            let Some(at) = ledger.rules.iter().position(|r| r.id == id) else {
                return Err(RemoveError::NotFound.into_error(id));
            };
            // Only the worker reads it: Claude Code holds nothing of it.
            if ledger.rules[at].kind.is_some() {
                ledger.rules.remove(at);
                save(&path, &ledger).map_err(|e| RemoveError::Io(e.to_string()).into_error(id))?;
                tracing::info!(session = %owner, rule = %id, "removed a conversation rule");
                return Ok(json!({ "removed": true, "state": "removed" }));
            }
            let rule = &mut ledger.rules[at];
            if rule.state != REMOVING {
                rule.state = REMOVING.into();
                save(&path, &ledger).map_err(|e| RemoveError::Io(e.to_string()).into_error(id))?;
            }
        }
        // Not protected while the worker is away until the gate's file says
        // so: the error is the answer, and removing again writes it again.
        self.write_gate_file().map_err(|e| {
            RemoveError::Io(format!("the gate's file could not be written: {e}")).into_error(id)
        })?;
        // Claude Code not running: the rule went with its session, and no
        // session since armed it. Not known (the daemon did not answer, or
        // listed the session in a row it could not read): it may still hold it.
        let running = self.session_running(&owner).await;
        let state = if running == Some(false) {
            // Read again after the wait: a rule recorded meanwhile stays.
            let _lock = rules_lock();
            let (path, mut ledger) = self
                .ledger_of(&owner)
                .map_err(|e| RemoveError::Io(e.to_string()).into_error(id))?;
            ledger.rules.retain(|r| r.id != id);
            save(&path, &ledger).map_err(|e| RemoveError::Io(e.to_string()).into_error(id))?;
            "removed"
        } else {
            REMOVING
        };
        let _ = self.write_gate_file();
        tracing::info!(session = %owner, rule = %id, %state, "removing a conversation permission rule");
        Ok(json!({ "removed": true, "state": state }))
    }

    /// Whether Claude Code runs the conversation's session: None when the
    /// daemon could not say (`claude agents` failed).
    async fn session_running(&self, owner: &str) -> Option<bool> {
        if self.pane(owner).is_some() {
            return Some(true);
        }
        let Some(bg_id) = self.with(owner, |s| s.bg.clone()).flatten() else {
            return Some(false);
        };
        match bg::find_strict(&self.claude_config(owner), &bg_id).await {
            Ok(found) => Some(found.is_some()),
            Err(error) => {
                tracing::warn!(%error, session = %owner, "could not tell whether Claude Code runs");
                None
            }
        }
    }

    /// The conversation goes to another agent: what the person allowed for good
    /// in it was allowed to this one.
    pub(crate) fn end_rules(&self, id: &str) -> Result<(), String> {
        let ended = {
            let _lock = rules_lock();
            save(
                &session_file(&self.config.state_dir, id),
                &Ledger::default(),
            )
        };
        let _ = self.write_gate_file();
        ended.map_err(|e| format!("what was always allowed in the conversation did not end: {e}"))
    }

    /// Restarts, at their first idle point, the sessions whose removed
    /// conversation rules Claude Code still holds (D13), then forgets those
    /// rules: the next turn resumes the session without them.
    pub async fn rules_tick(self: &Arc<Self>) {
        // What the gate asks while the worker is away follows the ledgers.
        let _ = self.write_gate_file();
        let ids: Vec<String> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none())
                .map(|s| s.session_id.clone())
                .collect()
        };
        for id in ids {
            // Unreadable: nothing is known to drop (the gate keeps asking).
            let Ok((path, ledger)) = self.ledger_of(&id) else {
                continue;
            };
            if !ledger.rules.iter().any(|r| r.state == REMOVING) {
                continue;
            }
            if !self.rules_idle(&id) {
                continue;
            }
            let Some(launching) = self.with(&id, |s| s.launching.clone()) else {
                continue;
            };
            let Ok(_launching) = launching.try_lock() else {
                continue;
            };
            // The rules go only once Claude Code is known not to hold them:
            // a daemon that does not answer is asked again next time.
            if let Some(bg_id) = self.with(&id, |s| s.bg.clone()).flatten() {
                let config = self.claude_config(&id);
                match bg::find_strict(&config, &bg_id).await {
                    Ok(Some(row)) => {
                        // Busy for the daemon (a prompt typed in its terminal,
                        // a dialog), or here since the idle look (a turn the
                        // terminal started, which takes no launch lock): the
                        // next pass looks again.
                        let busy = row.busy();
                        let screen_busy = self
                            .pane(&id)
                            .is_some_and(|p| !crate::cli::pane::idle_screen(&p.screen()));
                        if busy || screen_busy || !self.rules_idle(&id) {
                            continue;
                        }
                        tracing::info!(session = %id, bg = %bg_id, "restarting Claude Code without the removed permission rules");
                        if self.with(&id, |s| s.background.busy()) == Some(true) {
                            tracing::info!(session = %id, "the restart ends the session's background shells and monitors");
                        }
                        let attached = self.pane(&id).is_some();
                        self.set_pane(&id, None);
                        let stopped = match bg::stop(&config, &bg_id).await {
                            Ok(_) => matches!(bg::find_strict(&config, &bg_id).await, Ok(None)),
                            Err(error) => {
                                tracing::warn!(%error, "stopping the session to drop its removed rules failed");
                                false
                            }
                        };
                        if !stopped {
                            // It may still run: its dialogs keep reaching the
                            // Chat (the terminal card watches the screen).
                            if attached && let Err(error) = self.attach(&id, &bg_id).await {
                                tracing::warn!(%error, session = %id, "attaching again after a stop not confirmed failed");
                            }
                            continue;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(%error, session = %id, "could not tell whether Claude Code still holds removed rules");
                        continue;
                    }
                }
            }
            // Claude Code would come back in the removed rule's mode: the
            // next start passes the mode the remaining rules give.
            if ledger
                .rules
                .iter()
                .any(|r| r.state == REMOVING && sets_mode(r))
            {
                let marked = self.with(&id, |s| match s.launch.as_mut() {
                    Some(launch) => {
                        launch.mode_reset = true;
                        true
                    }
                    None => false,
                });
                if marked == Some(true) {
                    tracing::info!(session = %id, "a removed rule set a permission mode: the next start passes the mode the remaining rules give");
                    self.save_state();
                }
            }
            {
                let _lock = rules_lock();
                match read_ledger(&path) {
                    Ok(mut ledger) => {
                        ledger.rules.retain(|r| r.state != REMOVING);
                        if let Err(error) = save(&path, &ledger) {
                            tracing::warn!(%error, "saving the permission rules failed");
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the permission rules could not be read; kept as they are");
                    }
                }
            }
            let _ = self.write_gate_file();
        }
    }

    /// Whether the conversation `id` is at an idle point a restart may take:
    /// no turn, card, hook, terminal card or sub-agent running (the launch
    /// lock aside, which the caller takes). Background shells and monitors
    /// do not hold it: one may run for ever, and the removed rule with it.
    /// They end with the restart.
    fn rules_idle(&self, id: &str) -> bool {
        self.with(id, |s| {
            s.turn.is_none()
                && s.asks.is_empty()
                && s.hooks_in_flight == 0
                && s.term_card.is_none()
                && s.held.is_none()
        }) == Some(true)
            && self.running_subagents(id) == 0
    }
}

/// A settings rule in words (the same readings as a card's rule).
fn rule_plain(text: &str, ctx: &LabelCtx) -> String {
    let (tool, content) = match text.split_once('(') {
        Some((tool, rest)) => (tool, rest.strip_suffix(')').unwrap_or(rest)),
        None => (text, ""),
    };
    let mut rule = json!({ "toolName": tool });
    if !content.is_empty() {
        rule["ruleContent"] = json!(content);
    }
    permission::readings(&[json!({ "type": "addRules", "rules": [rule] })], ctx).1
}

/// A file outside the project, as the rules screen shows it: under `~` when it
/// is in the home folder, else absolute (permission-requests P77: it read
/// "../../home/.claude/settings.json", relative to the project).
fn home_path(path: &Path, home: Option<&std::ffi::OsStr>) -> String {
    if let Some(home) = home.filter(|h| !h.is_empty())
        && let Ok(rest) = path.strip_prefix(home)
    {
        return if rest.as_os_str().is_empty() {
            "~".into()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests;
