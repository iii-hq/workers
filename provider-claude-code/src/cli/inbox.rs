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
const LOCKED: &str = "Your organization's settings decide this.";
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

/// A deadline of the variable, in milliseconds: 0 or less is none, as Claude
/// Code has it (0 here).
fn milliseconds(said: &str) -> Option<u64> {
    let ms: i64 = said.trim().parse().ok()?;
    Some(ms.max(0) as u64)
}

/// The deadline Claude Code's settings have for held messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    /// `dialogExpiry`, which an empty variable leaves to decide: None waits
    /// for good.
    Setting(Option<u64>),
    /// The variable itself, under `env` ([`milliseconds`]). One in the
    /// settings a session starts with hides it, an empty one too (2.1.357):
    /// the same has to be there.
    Variable(u64),
}

/// The deadline the organization or the person chose, in `files` (the first
/// that says wins), if any did. Claude Code reads neither the variable nor
/// `dialogExpiry` in a project's files.
fn chosen(files: &[PathBuf]) -> Option<Own> {
    let read: Vec<Value> = files.iter().map(|file| read(file)).collect();
    let variable = read.iter().find_map(|settings| {
        let set = &settings["env"][TIMEOUT_ENV];
        match set.as_i64() {
            Some(ms) => Some(ms.max(0) as u64),
            None => milliseconds(set.as_str()?),
        }
    });
    if let Some(ms) = variable {
        return Some(Own::Variable(ms));
    }
    read.iter()
        .find_map(|settings| {
            Some(match settings[EXPIRY_KEY].as_str()? {
                "never" => None,
                "60s" => Some(60 * 1_000),
                "5m" => Some(5 * 60 * 1_000),
                "10m" => Some(10 * 60 * 1_000),
                _ => return None,
            })
        })
        .map(Own::Setting)
}

/// [`chosen`], for a conversation on the folder of `config`.
pub fn own_deadline(config: &Config) -> Option<Own> {
    // Of the organization's files, the last one wins.
    let files: Vec<PathBuf> = managed_files()
        .into_iter()
        .rev()
        .chain([config.config_dir.join("settings.json")])
        .collect();
    chosen(&files)
}

/// The deadline the settings file of a session about to start has
/// (`Launch::waits_ms`; 0 waits for good): what the person's own variable
/// says, else, unless `dialogExpiry` decides, the one in the worker's
/// environment, else [`WAIT_MS`].
pub fn given_ms(own: Option<Own>) -> Option<u64> {
    match own {
        Some(Own::Setting(_)) => None,
        Some(Own::Variable(ms)) => Some(ms),
        None => Some(
            std::env::var(TIMEOUT_ENV)
                .ok()
                .and_then(|ms| milliseconds(&ms))
                .unwrap_or(WAIT_MS),
        ),
    }
}

/// When Claude Code drops a message it held at `held_ms`, for a session
/// started to wait `waits` (`Launch::waits_ms`); None when it waits for good.
pub fn expires_ms(waits: Option<u64>, own: Option<Own>, held_ms: u64) -> Option<u64> {
    let ms = match (waits, own) {
        (Some(ms), _) | (None, Some(Own::Variable(ms))) => Some(ms),
        (None, Some(Own::Setting(ms))) => ms,
        (None, None) => Some(DEFAULT_MS),
    }?;
    // 0 waits for good, and the worker's own is too far to say.
    (ms != 0 && ms != WAIT_MS).then(|| held_ms.saturating_add(ms))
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
        // A file, for `claude` where the conversation runs, or the settings
        // themselves.
        Some(match serde_json::from_str::<Value>(settings) {
            Ok(settings) => settings,
            Err(_) => read(&cwd.join(settings)),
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

/// What the settings file `file` says; an error when it cannot be read as
/// one, which is not to say nothing.
fn said(file: &Path) -> Result<Value, String> {
    let read = match std::fs::read(file) {
        Ok(bytes) => edit::value_of(Some(&bytes), KEY),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(e) => Err(format!("could not be read ({e})")),
    };
    read.map_err(|why| format!("{} {why}", file.display()))
}

/// `claude-code::inbox::get`'s answer, from the settings files `files` and
/// the managed ones. Some that accept and some that do not is `always` false
/// with the value `accept`.
fn state(files: &[PathBuf], managed: &[PathBuf]) -> Result<Value, String> {
    let known = |value: &Value| {
        value
            .as_str()
            .filter(|v| [ACCEPT, "hold", "refuse"].contains(v))
            .map(str::to_string)
    };
    if let Some(value) = managed_value(managed) {
        return Ok(json!({
            "v": 1,
            "always": value == ACCEPT,
            "value": known(&value),
            "locked": { "text": LOCKED },
        }));
    }
    let values = files
        .iter()
        .map(|file| said(file))
        .collect::<Result<Vec<_>, _>>()?;
    let always = !values.is_empty() && values.iter().all(|v| v == ACCEPT);
    // With none that accepts, the worker's own folder's.
    let value = values
        .iter()
        .find(|v| *v == ACCEPT)
        .or(values.first())
        .and_then(known);
    Ok(json!({ "v": 1, "always": always, "value": value, "locked": null }))
}

/// The settings files that turning `always` on writes, and what each said
/// before (Null: nothing). One that says `accept` already is none of them.
pub type Over = Vec<(PathBuf, Value)>;

/// The files of `files` to write for `always`; an error, with none written
/// yet, when one cannot be read.
fn over(files: &[PathBuf]) -> Result<Over, String> {
    let mut over = Vec::new();
    for file in files {
        let said = said(file)?;
        if said != ACCEPT {
            over.push((file.clone(), said));
        }
    }
    Ok(over)
}

/// Whether each file of `over` says `accept` now.
pub(crate) fn all_accept(over: &[(PathBuf, Value)]) -> bool {
    over.iter()
        .all(|(file, _)| said(file).is_ok_and(|said| said == ACCEPT))
}

/// Turns `always` on in the files of `over`: in every one, or in none. When
/// one cannot be written, those written before it say again what they did.
fn turn_on(over: &[(PathBuf, Value)]) -> Result<(), String> {
    for (at, (file, was)) in over.iter().enumerate() {
        let written = edit::rewrite(file, |before| {
            if edit::value_of(before, KEY)? != *was {
                return Err("changed meanwhile".into());
            }
            edit::with_key(before, KEY, &json!(ACCEPT))
        });
        if let Err(why) = written {
            return Err(match take_back(&over[..at]) {
                Ok(()) => why,
                Err(left) => format!(
                    "{why}. Taking it back failed too, so conversations on these settings now take every message: {left}"
                ),
            });
        }
    }
    Ok(())
}

/// Has each file of `over` that says `accept` say what it did before. What
/// anyone else wrote since stays. All are tried; an error names those that
/// may still say `accept`.
fn take_back(over: &[(PathBuf, Value)]) -> Result<(), String> {
    let mut left = Vec::new();
    for (file, was) in over {
        let done = edit::rewrite(file, |now| {
            if edit::value_of(now, KEY)? != ACCEPT {
                Ok(None)
            } else if was.is_null() {
                edit::without_key(now, KEY)
            } else {
                edit::with_key(now, KEY, was)
            }
        });
        left.extend(done.err());
    }
    if left.is_empty() {
        Ok(())
    } else {
        Err(left.join("; "))
    }
}

fn error(code: &str, message: String) -> Error {
    Error::Remote {
        code: code.into(),
        message,
        stacktrace: None,
    }
}

fn unreadable(why: String) -> Error {
    error(
        "invocation_failed",
        format!("Claude Code's settings could not be read: {why}"),
    )
}

fn written(done: Result<Result<(), String>, tokio::task::JoinError>) -> Result<(), Error> {
    done.unwrap_or_else(|e| Err(e.to_string())).map_err(|why| {
        error(
            "invocation_failed",
            format!("Claude Code's settings could not be written: {why}"),
        )
    })
}

/// An error when the organization decides: nothing of the person's counts.
fn unlocked() -> Result<(), Error> {
    match managed_value(&managed_files()) {
        Some(_) => Err(error("locked", LOCKED.into())),
        None => Ok(()),
    }
}

impl Worker {
    /// The Claude Code folders the worker knows by itself: its own, and the
    /// ones its conversations run in.
    pub fn known_folders(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.config.config_dir.clone()];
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

    /// Every Claude Code folder: [`Self::known_folders`] and each account's.
    /// An error when the accounts cannot be listed, not when there are none.
    pub async fn claude_folders(&self) -> Result<Vec<PathBuf>, String> {
        let accounts = self
            .accounts
            .folders()
            .await
            .map_err(|error| error.message())?;
        let mut dirs = self.known_folders();
        for dir in accounts {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        Ok(dirs)
    }

    /// The settings files `claude-code::inbox` reads and writes. All of
    /// them, or an error: what is said is said of every conversation.
    async fn inbox_files(&self) -> Result<Vec<PathBuf>, Error> {
        match self.claude_folders().await {
            Ok(dirs) => Ok(user_files(&dirs)),
            Err(why) => Err(error(
                "invocation_failed",
                format!("The Claude Code accounts could not be listed: {why}"),
            )),
        }
    }

    /// `claude-code::inbox::get`.
    pub async fn inbox_get(&self) -> Result<Value, Error> {
        state(&self.inbox_files().await?, &managed_files()).map_err(unreadable)
    }

    /// `claude-code::inbox::set`.
    pub async fn inbox_set(self: &Arc<Self>, always: bool) -> Result<Value, Error> {
        let _grants = self.grants.lock().await;
        if always {
            let over = self.inbox_over().await?;
            self.inbox_on(over).await?;
        } else {
            unlocked()?;
            // Before the files: no answer given earlier turns it on again.
            let kept = self.turned_off().await;
            let files = self.inbox_files().await?;
            let off = files.into_iter().map(|file| (file, Value::Null)).collect();
            self.inbox_back(off).await?;
            if kept.is_err()
                && let Err(why) = self.save_now().await
            {
                return Err(error(
                    "invocation_failed",
                    format!(
                        "It is off, but the worker could not save that yet ({why}). If the worker restarts before it can, an answer given earlier may turn it on again."
                    ),
                ));
            }
        }
        tracing::info!(
            always,
            "messages from other conversations: the setting changed"
        );
        self.inbox_get().await
    }

    /// What turning `always` on writes over, with nothing written yet.
    pub(crate) async fn inbox_over(&self) -> Result<Over, Error> {
        unlocked()?;
        over(&self.inbox_files().await?).map_err(unreadable)
    }

    /// Turns `always` on in the files of `over`: all of them, or none.
    pub(crate) async fn inbox_on(&self, over: Over) -> Result<(), Error> {
        written(tokio::task::spawn_blocking(move || turn_on(&over)).await)
    }

    /// [`take_back`].
    pub(crate) async fn inbox_back(&self, over: Over) -> Result<(), Error> {
        written(tokio::task::spawn_blocking(move || take_back(&over)).await)
    }
}

#[cfg(test)]
mod tests;
