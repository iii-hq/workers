//! The account a turn's agent runs on (harness-hub W8). The harness
//! resolves it (the conversation's choice, its project's pin, else the
//! family's default) and hands it over with the turn; the worker that holds
//! the family names the account's folder, and the agent starts with it:
//! Codex's `CODEX_HOME`. An account that can't be placed fails the turn in
//! words and never runs on another one (D308); a turn with no account runs
//! as before.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::builtin::{CODEX_FAMILY, account_home};
use crate::host::Host;
use crate::runtime::TurnAccount;

/// Codex's owner names an account's `CODEX_HOME` (internal, harness-hub W8).
pub const CODEX_HOME_FN: &str = "provider::openai-codex::accounts::home";

/// How long the owner is given to name the folder: it links what an added
/// account shares the first time (P87).
pub const HOME_TIMEOUT_MS: u64 = 5_000;

/// The session metadata key the apps read the account in use from (§2.9,
/// D390), as provider-claude-code writes it for Claude Code.
pub const IN_USE_KEY: &str = "account_in_use";

pub const PATCH_META_FN: &str = "session::patch-meta";

const PATCH_TIMEOUT_MS: u64 = 5_000;

/// Where a turn's agent runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placed {
    /// The account, when the turn has one its agent starts on.
    pub account: Option<TurnAccount>,
    /// The variable and the folder the agent starts with; none: what its
    /// entry says (`~/.codex`).
    pub home: Option<(&'static str, String)>,
    /// The account is the family's built-in one, the agent's own sign-in.
    pub builtin: bool,
}

impl Placed {
    /// The folder the agent keeps its sessions in, when it isn't its own.
    pub fn folder(&self) -> Option<&str> {
        self.home.as_ref().map(|(_, folder)| folder.as_str())
    }

    pub fn account_id(&self) -> Option<&str> {
        self.account.as_ref().map(|account| account.id.as_str())
    }
}

/// The function that names a folder of `family`, when a worker holds it.
fn home_function(family: &str) -> Option<&'static str> {
    (family == CODEX_FAMILY).then_some(CODEX_HOME_FN)
}

/// Places a turn of `agent` (its name) whose row runs on `family`, on the
/// `account` the harness resolved. `Err` is the words the turn fails with.
pub async fn place(
    host: &dyn Host,
    family: Option<&str>,
    account: Option<&TurnAccount>,
    agent: &str,
) -> Result<Placed, String> {
    let (Some(family), Some(account)) = (family, account) else {
        return Ok(Placed::default());
    };
    // An account of another family is nothing this agent can run on.
    let (Some(variable), Some(function)) = (account_home(family), home_function(family)) else {
        return Ok(Placed::default());
    };
    if account.family.as_deref() != Some(family) {
        return Ok(Placed::default());
    }
    let named = account.named();
    let payload = json!({ "account": account.id });
    let answer = match host.call(function, payload, HOME_TIMEOUT_MS).await {
        Ok(answer) => answer,
        // An older owner names no folder: the default account runs as
        // before, a chosen one never on another (D308, D476).
        Err(error) if absent(&error) && account.source.as_deref() == Some("global") => {
            return Ok(Placed::default());
        }
        Err(error) if absent(&error) => {
            return Err(format!(
                "The {agent} account {named} can't be used now: the worker that holds the {agent} accounts doesn't name its folder. Update provider-openai-codex, or choose the default account for this conversation."
            ));
        }
        Err(error) => return Err(refused(agent, named, &error)),
    };
    let builtin = answer["builtin"].as_bool().unwrap_or(false);
    let home = match answer["codex_home"].as_str().filter(|h| !h.is_empty()) {
        None if builtin => None,
        None => {
            return Err(format!(
                "The {agent} account {named} has no folder: sign in to it again in Agents › Harnesses, or choose another account for this conversation."
            ));
        }
        // Another computer's or container's folder runs nothing here (D477).
        Some(folder) if !Path::new(folder).is_dir() => {
            return Err(format!(
                "The {agent} account {named} has no folder on the computer {agent} runs on ({folder}): sign in to it again in Agents › Harnesses, or choose another account for this conversation."
            ));
        }
        Some(folder) => Some((variable, folder.to_string())),
    };
    Ok(Placed {
        account: Some(account.clone()),
        home,
        builtin,
    })
}

/// The function isn't there: an older worker, or none. Only the engine's
/// code: an owner's words may say "not found" of an account.
fn absent(error: &str) -> bool {
    error.contains("function_not_found")
}

/// The owner's own words when its error is its refusal, else ours: never
/// the error itself, which a transport may have filled.
fn refused(agent: &str, named: &str, error: &str) -> String {
    let said = error
        .find('{')
        .and_then(|at| serde_json::from_str::<Value>(&error[at..]).ok())
        .and_then(|refusal| refusal["message"].as_str().map(str::to_string))
        .filter(|message| !message.is_empty());
    match said {
        Some(message) => format!("The {agent} account {named} can't be used now. {message}"),
        None => format!(
            "The {agent} account {named} can't be used now: the worker that holds it didn't answer. Try again in a moment."
        ),
    }
}

/// Says which account the conversation's agent runs on (D469), once a process
/// started on it: `metadata.account_in_use` (§2.9), or no key when the
/// process runs on no account the harness named (never a guess). A failed
/// write stays `due` for the next turn on the same process; a
/// session-manager without `session::patch-meta` is let be.
pub fn write_in_use(
    host: Arc<dyn Host>,
    session_id: &str,
    account: Option<&str>,
    due: Arc<AtomicBool>,
) {
    if !due.load(Ordering::SeqCst) {
        return;
    }
    let payload = match account {
        Some(account) => json!({
            "session_id": session_id,
            "set": { IN_USE_KEY: account },
            "touch": false,
        }),
        None => json!({ "session_id": session_id, "unset": [IN_USE_KEY], "touch": false }),
    };
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        match host.call(PATCH_META_FN, payload, PATCH_TIMEOUT_MS).await {
            Ok(_) => due.store(false, Ordering::SeqCst),
            Err(error) if absent(&error) => {
                tracing::debug!(%session_id, "no session::patch-meta: the account in use is not written");
                due.store(false, Ordering::SeqCst);
            }
            Err(error) => {
                tracing::warn!(%session_id, %error, "could not write the account in use; tried again at the next turn");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_s_words_are_kept_and_nothing_else_of_its_error() {
        let error = r#"remote error (invocation_failed): handler error: {"code":"failed","message":"The Codex account \"studio\" has no folder any more: sign in to it again, or remove it."}"#;
        assert_eq!(
            refused("Codex", "Studio", error),
            "The Codex account Studio can't be used now. The Codex account \"studio\" has no folder any more: sign in to it again, or remove it."
        );
        let error = "timed out after 5000 ms at ws://127.0.0.1:1/?token=abc";
        let words = refused("Codex", "Studio", error);
        assert!(
            !words.contains("token") && words.contains("didn't answer"),
            "{words}"
        );
    }
}
