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
//! whose suggestions hold every entry of an active rule is allowed at once
//! with them again; and a removed rule is undone with the next allow
//! (`removeRules`, `removeDirectories`, the default mode) and by restarting
//! the session at its first idle point.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iii_sdk::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::cli::bg;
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
}

impl Rule {
    pub fn entries(&self) -> Vec<Value> {
        if self.updates.is_empty() {
            vec![self.update.clone()]
        } else {
            self.updates.clone()
        }
    }

    fn canonical(&self) -> Vec<String> {
        let mut out: Vec<String> = self.entries().iter().map(permission::canonical).collect();
        out.sort();
        out
    }
}

/// `<state>/rules/<conversation>.json`.
pub fn session_file(state: &Path, session_id: &str) -> PathBuf {
    let safe: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    state.join("rules").join(format!("{safe}.json"))
}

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

pub fn load(path: &Path) -> Ledger {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Writes `bytes` to `path` through a temporary file in the same folder,
/// renamed over it: a reader sees the old file or the new one, never half.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", random_hex(4)));
    std::fs::write(&tmp, bytes)?;
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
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

/// The active conversation rule whose every entry is among `suggestions`
/// (canonical JSON, destination ignored): the request is allowed with it.
pub fn rearm<'a>(ledger: &'a Ledger, suggestions: &[Value]) -> Option<&'a Rule> {
    let offered: Vec<String> = suggestions.iter().map(permission::canonical).collect();
    ledger.rules.iter().find(|r| {
        r.scope == "session"
            && r.state == ACTIVE
            && r.canonical().iter().all(|c| offered.contains(c))
    })
}

/// Claude Code's file-editing tools, which its "accept edits" mode covers.
pub const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

fn accepts_edits(entry: &Value) -> bool {
    entry["type"] == "setMode" && entry["mode"] == "acceptEdits"
}

/// The active conversation rule "Allow all edits" (accept edits, with the
/// folders it added) for an edit inside the conversation's folders. Claude
/// Code 2.1.346 restores the mode's name on a resume but not what it allows,
/// and then suggests nothing for an edit (`permission_mode: acceptEdits`,
/// no suggestions): [`rearm`] alone would ask again.
pub fn rearm_edits<'a>(ledger: &'a Ledger, tool: &str, edit_inside: bool) -> Option<&'a Rule> {
    if !edit_inside || !EDIT_TOOLS.contains(&tool) {
        return None;
    }
    ledger.rules.iter().find(|r| {
        let entries = r.entries();
        r.scope == "session"
            && r.state == ACTIVE
            && entries.iter().any(accepts_edits)
            && entries
                .iter()
                .all(|e| accepts_edits(e) || e["type"] == "addDirectories")
    })
}

/// Adds `rule`, in place of an active one with the same entries.
pub fn record(ledger: &mut Ledger, rule: Rule) {
    let same = rule.canonical();
    ledger
        .rules
        .retain(|r| !(r.scope == rule.scope && r.state == ACTIVE && r.canonical() == same));
    ledger.rules.push(rule);
}

/// The entries that undo the removing rules not undone yet, marked sent.
pub fn take_undo(ledger: &mut Ledger) -> Vec<Value> {
    let mut out = Vec::new();
    for rule in ledger
        .rules
        .iter_mut()
        .filter(|r| r.state == REMOVING && !r.undo_sent)
    {
        out.extend(rule.entries().iter().filter_map(permission::undo));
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

/// Removes the rule `id` (`l_<behavior>:<index>:<sha8>`) from the settings
/// file `path`, keeping every other key; answers the rule's text.
pub fn remove_settings_rule(path: &Path, id: &str) -> Result<String, RemoveError> {
    let rest = id.strip_prefix("l_").ok_or(RemoveError::NotFound)?;
    let mut parts = rest.splitn(3, ':');
    let (Some(behavior), Some(index), Some(hash)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(RemoveError::NotFound);
    };
    let index: usize = index.parse().map_err(|_| RemoveError::NotFound)?;
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(RemoveError::RuleChanged),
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
    let mut out =
        serde_json::to_vec_pretty(&settings).map_err(|e| RemoveError::Io(e.to_string()))?;
    out.push(b'\n');
    write_atomic(path, &out).map_err(|e| RemoveError::Io(e.to_string()))?;
    Ok(text)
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
    fn rules_owner(&self, id: &str) -> Option<String> {
        self.with(id, |s| {
            s.parent.clone().unwrap_or_else(|| s.session_id.clone())
        })
    }

    fn session_ledger(&self, id: &str) -> (PathBuf, Ledger) {
        let path = session_file(&self.config.state_dir, id);
        let ledger = load(&path);
        (path, ledger)
    }

    /// Before a card: the active conversation rule this request's
    /// suggestions hold (D13's re-arm), as the entries to allow it with.
    pub fn rearm_rule(
        &self,
        id: &str,
        suggestions: &[Value],
        tool: &str,
        edit_inside: bool,
    ) -> Option<(String, Vec<Value>)> {
        let owner = self.rules_owner(id)?;
        let (_, ledger) = self.session_ledger(&owner);
        let rule =
            rearm(&ledger, suggestions).or_else(|| rearm_edits(&ledger, tool, edit_inside))?;
        let entries = rule
            .entries()
            .iter()
            .map(|e| permission::with_destination(e, "session"))
            .collect();
        Some((rule.text.clone(), entries))
    }

    /// The entries that undo the conversation's removed rules, sent with
    /// this allow (D13); the rules are marked undone.
    pub fn undo_entries(&self, id: &str) -> Vec<Value> {
        let Some(owner) = self.rules_owner(id) else {
            return Vec::new();
        };
        let (path, mut ledger) = self.session_ledger(&owner);
        let out = take_undo(&mut ledger);
        if !out.is_empty()
            && let Err(error) = save(&path, &ledger)
        {
            tracing::warn!(%error, "saving the permission rules failed");
        }
        out
    }

    /// Records an Always choice: a conversation rule in the ledger, a
    /// project rule's who and when beside its settings file.
    pub fn record_rule(&self, id: &str, decision: &Decision, by: Option<&str>, question: &str) {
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
            let mut ledger = load(&path);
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
                    });
                }
            }
            save(&path, &ledger)
        } else {
            let (path, mut ledger) = self.session_ledger(&owner);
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
                },
            );
            save(&path, &ledger)
        };
        if let Err(error) = saved {
            tracing::warn!(%error, "saving the permission rules failed");
        }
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

    /// `claude-code::permissions::list`.
    pub fn permissions_list(&self, session_id: &str) -> Result<Value, Error> {
        let owner = self
            .rules_owner(session_id)
            .ok_or_else(|| RemoveError::NotFound.into_error(session_id))?;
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
                json!({
                    "id": r.id, "text": r.text, "plain": r.plain, "behavior": "allow",
                    "state": r.state, "by": r.by, "at_ms": r.at_ms,
                })
            })
            .collect();
        let records = load(&project_file(&self.config.state_dir, &cwd));
        let local_path = Path::new(&cwd).join(".claude/settings.local.json");
        let team_path = Path::new(&cwd).join(".claude/settings.json");
        let global_path = config.config_dir.join("settings.json");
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
                "subtitle": format!("{} on this machine", crate::cli::labels::request_path(&global_path.to_string_lossy(), &ctx)),
                "file": global_path.to_string_lossy(), "removable": false,
                "rules": rows(&files[2], "g", false),
            },
        ]);
        let session_mode = ledger
            .rules
            .iter()
            .filter(|r| r.state == ACTIVE)
            .flat_map(|r| r.entries())
            .find(|e| e["type"] == "setMode")
            .and_then(|e| e["mode"].as_str().map(str::to_string));
        // Background sessions start in auto unless told otherwise.
        let mode = session_mode
            .or_else(|| args_mode(&self.config.claude_args))
            .or_else(|| {
                files
                    .iter()
                    .flatten()
                    .find_map(|f| f["permissions"]["defaultMode"].as_str().map(str::to_string))
            })
            .unwrap_or_else(|| "auto".into());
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
        Ok(json!({ "groups": groups, "mode": mode, "directories": directories }))
    }

    /// `claude-code::permissions::remove`.
    pub async fn permissions_remove(
        self: &Arc<Self>,
        session_id: &str,
        id: &str,
    ) -> Result<Value, Error> {
        let owner = self
            .rules_owner(session_id)
            .ok_or_else(|| RemoveError::NotFound.into_error(id))?;
        if id.starts_with("t_") || id.starts_with("g_") {
            return Err(RemoveError::NotRemovable.into_error(id));
        }
        if id.starts_with("l_") {
            let cwd = self.with(&owner, |s| s.cwd.clone()).unwrap_or_default();
            let path = Path::new(&cwd).join(".claude/settings.local.json");
            let text = remove_settings_rule(&path, id).map_err(|e| e.into_error(id))?;
            let records_path = project_file(&self.config.state_dir, &cwd);
            let mut records = load(&records_path);
            let before = records.rules.len();
            records.rules.retain(|r| r.text != text);
            if records.rules.len() != before
                && let Err(error) = save(&records_path, &records)
            {
                tracing::warn!(%error, "saving the project's permission records failed");
            }
            tracing::info!(session = %owner, rule = %text, "removed a project permission rule");
            return Ok(json!({ "removed": true, "state": "removed" }));
        }
        let (path, mut ledger) = self.session_ledger(&owner);
        let Some(rule) = ledger.rules.iter_mut().find(|r| r.id == id) else {
            return Err(RemoveError::NotFound.into_error(id));
        };
        // Claude Code not running: the rule went with its session.
        let running = self.pane(&owner).is_some()
            || match self.with(&owner, |s| s.bg.clone()).flatten() {
                Some(bg_id) => matches!(
                    bg::find(&self.claude_config(&owner), &bg_id).await,
                    Ok(Some(_))
                ),
                None => false,
            };
        let state = if running {
            rule.state = REMOVING.into();
            REMOVING
        } else {
            ledger.rules.retain(|r| r.id != id);
            "removed"
        };
        save(&path, &ledger).map_err(|e| RemoveError::Io(e.to_string()).into_error(id))?;
        tracing::info!(session = %owner, rule = %id, %state, "removing a conversation permission rule");
        Ok(json!({ "removed": true, "state": state }))
    }

    /// Restarts, at their first idle point, the sessions whose removed
    /// conversation rules Claude Code still holds (D13), then forgets those
    /// rules: the next turn resumes the session without them.
    pub async fn rules_tick(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none())
                .map(|s| s.session_id.clone())
                .collect()
        };
        for id in ids {
            let (path, ledger) = self.session_ledger(&id);
            if !ledger.rules.iter().any(|r| r.state == REMOVING) {
                continue;
            }
            let idle = self.with(&id, |s| {
                s.turn.is_none()
                    && s.asks.is_empty()
                    && s.hooks_in_flight == 0
                    && s.term_card.is_none()
                    && !s.background.busy()
                    && s.launching.try_lock().is_ok()
            });
            if idle != Some(true) {
                continue;
            }
            let Some(launching) = self.with(&id, |s| s.launching.clone()) else {
                continue;
            };
            let Ok(_launching) = launching.try_lock() else {
                continue;
            };
            if let Some(bg_id) = self.with(&id, |s| s.bg.clone()).flatten() {
                let config = self.claude_config(&id);
                if matches!(bg::find(&config, &bg_id).await, Ok(Some(_))) {
                    tracing::info!(session = %id, bg = %bg_id, "restarting Claude Code without the removed permission rules");
                    self.set_pane(&id, None);
                    if let Err(error) = bg::stop(&config, &bg_id).await {
                        tracing::warn!(%error, "stopping the session to drop its removed rules failed");
                        continue;
                    }
                }
            }
            let mut ledger = load(&path);
            ledger.rules.retain(|r| r.state != REMOVING);
            if let Err(error) = save(&path, &ledger) {
                tracing::warn!(%error, "saving the permission rules failed");
            }
        }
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

#[cfg(test)]
mod tests;
