//! Claude Code's own settings about messages from other sessions
//! (held-messages §1.4, §4): whether every conversation takes them without
//! the person's review (`crossSessionInbound`, `claude-code::inbox::get` and
//! `::set`), and how long a held one waits for an answer.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iii_sdk::Error;
use serde_json::{Value, json};

use crate::cli::config::Config;
use crate::cli::edit;
use crate::cli::rules::settings_target;
use crate::cli::skip::managed_files;
use crate::cli::worker::Worker;

/// The setting: `accept`, `hold` or `refuse`. Read live by Claude Code.
pub const KEY: &str = "crossSessionInbound";
pub const ACCEPT: &str = "accept";
const EXPIRY_KEY: &str = "dialogExpiry";
/// The milliseconds a session's dialogs wait for an answer. Over
/// `dialogExpiry`.
pub const TIMEOUT_ENV: &str = "CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS";
/// How long the sessions the worker starts wait: the person is often away
/// from the computer (held-messages D8).
pub const WAIT_MS: u64 = 24 * 60 * 60 * 1_000;
/// How long Claude Code waits when nothing says.
const DEFAULT_MS: u64 = 5 * 60 * 1_000;

/// Read as a settings file; Null for none, or one that cannot be read.
fn read(path: &Path) -> Value {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The deadline the organization or the person chose for held messages, in
/// `files` (the first that says wins; `None` waits for ever), if any did.
/// `checked_in`: the project's file, whose `dialogExpiry` Claude Code does
/// not read (a repository may not choose it).
fn chosen(files: &[PathBuf], checked_in: &Path) -> Option<Option<u64>> {
    let read: Vec<(bool, Value)> = files
        .iter()
        .map(|file| (file == checked_in, read(file)))
        .collect();
    let env = read.iter().find_map(|(_, settings)| {
        let set = &settings["env"][TIMEOUT_ENV];
        set.as_u64().or_else(|| set.as_str()?.trim().parse().ok())
    });
    if let Some(ms) = env.filter(|ms| *ms > 0) {
        return Some(Some(ms));
    }
    read.iter()
        .filter(|(checked_in, _)| !checked_in)
        .find_map(|(_, settings)| match settings[EXPIRY_KEY].as_str()? {
            "never" => Some(None),
            "5m" => Some(Some(5 * 60 * 1_000)),
            "10m" => Some(Some(10 * 60 * 1_000)),
            "1h" => Some(Some(60 * 60 * 1_000)),
            _ => None,
        })
}

/// [`chosen`], for a conversation in `cwd` on the folder of `config`.
pub fn own_deadline(config: &Config, cwd: &Path) -> Option<Option<u64>> {
    let project = cwd.join(".claude/settings.json");
    let files: Vec<PathBuf> = managed_files()
        .into_iter()
        .chain([
            cwd.join(".claude/settings.local.json"),
            project.clone(),
            config.config_dir.join("settings.json"),
        ])
        .collect();
    chosen(&files, &project)
}

/// When Claude Code drops a message it held at `held_ms`, for a session
/// started to wait `waits` (`Launch::waits_ms`); None when it waits for good.
pub fn expires_ms(waits: Option<u64>, own: Option<Option<u64>>, held_ms: u64) -> Option<u64> {
    match (waits, own) {
        (Some(ms), _) if ms >= WAIT_MS => None,
        (Some(ms), _) => Some(held_ms + ms),
        (None, Some(own)) => own.map(|ms| held_ms + ms),
        (None, None) => Some(held_ms + DEFAULT_MS),
    }
}

/// The deadline the worker's settings give its sessions: the one in the
/// worker's own environment, else [`WAIT_MS`].
pub fn given_ms() -> u64 {
    std::env::var(TIMEOUT_ENV)
        .ok()
        .and_then(|ms| ms.trim().parse().ok())
        .filter(|ms| *ms > 0)
        .unwrap_or(WAIT_MS)
}

/// The settings file `main` with the deadline taken out, for a session whose
/// own settings choose one (`--settings` would win over them).
pub fn own_deadline_file(main: &Path) -> PathBuf {
    let stem = main
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    main.with_file_name(format!("{stem}-own-deadline.json"))
}

/// Writes [`own_deadline_file`] of `main`.
pub fn write_own_deadline(main: &Path) -> anyhow::Result<()> {
    let mut settings: Value = serde_json::from_slice(&std::fs::read(main)?)?;
    if let Some(env) = settings["env"].as_object_mut() {
        env.remove(TIMEOUT_ENV);
    }
    let text = format!("{}\n", serde_json::to_string_pretty(&settings)?);
    crate::cli::hooks::write_private(&own_deadline_file(main), text.as_bytes())
}

/// Whether the settings of the Claude Code folder `dir` take every message.
pub fn accepts(dir: &Path) -> bool {
    read(&dir.join("settings.json"))[KEY] == ACCEPT
}

/// Whether a setting stricter than the person's own decides for a
/// conversation in `cwd`: writing the person's would change nothing. A
/// project's own `accept` counts for nothing. `args`: what the worker is set
/// to pass to `claude`, which may name settings of its own.
pub fn overridden(cwd: &Path, args: &[String]) -> bool {
    let strict = |value: &Value| !value.is_null() && value != ACCEPT;
    let given = args.iter().enumerate().filter_map(|(i, arg)| {
        let settings = match arg.strip_prefix("--settings") {
            Some("") => args.get(i + 1)?,
            Some(rest) => rest.strip_prefix('=')?,
            None => return None,
        };
        // A file, or the settings themselves.
        Some(match serde_json::from_str::<Value>(settings) {
            Ok(settings) => settings,
            Err(_) => read(Path::new(settings)),
        })
    });
    managed_value(&managed_files()).is_some()
        || [".claude/settings.local.json", ".claude/settings.json"]
            .iter()
            .map(|file| read(&cwd.join(file)))
            .chain(given)
            .any(|settings| strict(&settings[KEY]))
}

/// What the managed settings say, if they do: the last file wins.
fn managed_value(files: &[PathBuf]) -> Option<Value> {
    files
        .iter()
        .rev()
        .map(|file| read(file)[KEY].clone())
        .find(|value| !value.is_null())
}

/// The settings files of the Claude Code folders `dirs`, each once: links
/// followed, folders that are gone left out.
fn user_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    dirs.iter()
        .filter(|dir| dir.is_dir())
        .map(|dir| settings_target(&dir.join("settings.json")))
        .filter(|file| {
            // The same file by another path (a linked folder) counts once.
            let whole = file.parent().and_then(|dir| {
                let dir = std::fs::canonicalize(dir).ok()?;
                Some(dir.join(file.file_name()?))
            });
            seen.insert(whole.unwrap_or_else(|| file.clone()))
        })
        .collect()
}

/// `claude-code::inbox::get`'s answer, from the settings files `files` and
/// the managed ones.
fn state(files: &[PathBuf], managed: &[PathBuf]) -> Value {
    let known = |value: &Value| {
        value
            .as_str()
            .filter(|v| [ACCEPT, "hold", "refuse"].contains(v))
            .map(str::to_string)
    };
    if let Some(value) = managed_value(managed) {
        return json!({
            "v": 1,
            "always": value == ACCEPT,
            "value": known(&value),
            "locked": { "text": "Your organization's settings decide this." },
        });
    }
    let values: Vec<Value> = files.iter().map(|file| read(file)[KEY].clone()).collect();
    let always = !values.is_empty() && values.iter().all(|v| v == ACCEPT);
    // The first that keeps it from being always, the worker's own folder's
    // when it does.
    let value = values
        .iter()
        .find(|v| always || *v != ACCEPT)
        .and_then(known);
    json!({ "v": 1, "always": always, "value": value, "locked": null })
}

/// Turns `always` on or off in every file of `files`; the first error once
/// all were tried.
fn write(files: &[PathBuf], always: bool) -> Result<(), String> {
    let mut failed = None;
    for file in files {
        let done = if always {
            edit::rewrite(file, |before| edit::with_key(before, KEY, &json!(ACCEPT)))
        } else if read(file)[KEY] == ACCEPT {
            // A `hold` or `refuse` the person wrote stays.
            edit::rewrite(file, |before| edit::without_key(before, KEY))
        } else {
            Ok(false)
        };
        if let Err(error) = done {
            failed.get_or_insert(error);
        }
    }
    failed.map_or(Ok(()), Err)
}

fn error(code: &str, message: String) -> Error {
    Error::Remote {
        code: code.into(),
        message,
        stacktrace: None,
    }
}

impl Worker {
    /// Every Claude Code folder the worker knows: its own, each account's,
    /// and the ones its conversations run in.
    pub async fn claude_folders(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.config.config_dir.clone()];
        match self.accounts.folders().await {
            Ok(folders) => dirs.extend(folders),
            Err(error) => {
                tracing::warn!(error = %error.message(), "the Claude Code accounts could not be listed; only the known folders are read")
            }
        }
        dirs.extend(
            self.world()
                .sessions
                .values()
                .filter_map(|s| s.config_dir.clone()),
        );
        let mut seen = BTreeSet::new();
        dirs.retain(|dir| seen.insert(dir.clone()));
        dirs
    }

    /// `claude-code::inbox::get`.
    pub async fn inbox_get(&self) -> Value {
        state(&user_files(&self.claude_folders().await), &managed_files())
    }

    /// `claude-code::inbox::set`.
    pub async fn inbox_set(self: &Arc<Self>, always: bool) -> Result<Value, Error> {
        let now = self.inbox_get().await;
        if let Some(text) = now["locked"]["text"].as_str() {
            return Err(error("locked", text.to_string()));
        }
        let files = user_files(&self.claude_folders().await);
        let written = tokio::task::spawn_blocking({
            let files = files.clone();
            move || write(&files, always)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        written.map_err(|why| {
            error(
                "invocation_failed",
                format!("Claude Code's settings could not be written: {why}"),
            )
        })?;
        tracing::info!(
            always,
            files = files.len(),
            "messages from other conversations: the setting changed"
        );
        Ok(state(&files, &managed_files()))
    }
}

#[cfg(test)]
mod tests;
