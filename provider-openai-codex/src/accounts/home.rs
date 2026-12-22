//! `provider::openai-codex::accounts::home` (harness-hub W8): the folder a
//! Codex started for an account runs in, for the workers that start one
//! (acp-client's codex-acp, tmux's `codex` windows). Internal, and never
//! through `harness::accounts::*`: it names a folder, which no client needs.
//!
//! An added account's folder starts with nothing of the person's Codex but
//! its sign-in (P87). The first time a run asks for it, it gets links to what
//! the built-in folder has of the person's own settings ([`SHARED`]): never
//! `auth.json`, never sessions, history, logs or Codex's databases. Codex 0.159
//! and 0.172 write `config.toml` through such a link (measured: they resolve
//! it and replace the file it points at by a rename; the link stays), so
//! what the person changes in one account is there in every one.

use std::path::{Path, PathBuf};

use iii_harness_accounts::wire::Refusal;
use iii_harness_accounts::{Accounts, Place};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Codex, file};

pub const HOME_ID: &str = "provider::openai-codex::accounts::home";
pub const HOME_DESC: &str = "Internal, for the workers that start Codex (acp-client, tmux); denied to \
     agents and never called by the apps. Where Codex runs on an account: { account? } (an id; \
     absent or \"global\": the default account) -> { account, builtin, codex_home }. codex_home is \
     the folder to give Codex as CODEX_HOME, null for the built-in account while nothing sets one \
     (Codex's own ~/.codex: leave CODEX_HOME out). The first time an added account is asked for, \
     its folder gets links to the person's config.toml (only while it keeps sign-ins in files), \
     AGENTS.md, AGENTS.override.md, prompts, skills and rules in the built-in folder; never \
     auth.json or sessions. Errors are one JSON object {code, message, retry?}: unknown_account, \
     accounts_unavailable or busy (retry), failed (no folder).";

/// What an added account takes from the built-in folder (P87): the person's
/// settings and MCP servers, instructions, prompts, skills and command
/// rules. `config.toml` only while it keeps sign-ins in `auth.json`: an
/// account's Codex would look for its own in the keyring otherwise.
pub const SHARED: [&str; 6] = [
    "config.toml",
    "AGENTS.md",
    "AGENTS.override.md",
    "prompts",
    "skills",
    "rules",
];

/// The note, beside `accounts.json`, that an account got its links once:
/// what the person changes in its folder afterwards stays as they left it.
fn links_note(account: &str) -> String {
    format!("{account}.links.json")
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct HomeRequest {
    /// An account id; absent or `global`: the default account.
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct HomeResponse {
    /// The account's id (`default` is the built-in one).
    pub account: String,
    pub builtin: bool,
    /// The folder to start Codex with as `CODEX_HOME`; `null`: leave it
    /// unset (the built-in account, which nothing points elsewhere).
    pub codex_home: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Linked {
    linked: Vec<String>,
    at_ms: u64,
}

/// The answer of [`HOME_ID`].
pub async fn home(
    accounts: &Accounts<Codex>,
    request: HomeRequest,
) -> Result<HomeResponse, Refusal> {
    let place = accounts.place(request.account.as_deref()).await?;
    let codex = accounts.harness();
    let Some(folder) = place.folder.clone() else {
        return Err(Refusal::new(
            "failed",
            "Codex has nowhere to run: this worker's user has no home folder.",
        ));
    };
    // The built-in account is the agent's own folder, `~/.codex` unless
    // this worker was given another (D464).
    if place.builtin {
        return Ok(HomeResponse {
            account: place.account,
            builtin: true,
            codex_home: codex.home_is_set.then(|| folder.display().to_string()),
        });
    }
    // Never another folder: a pinned account that isn't there fails.
    if !folder.is_dir() {
        return Err(Refusal::new(
            "failed",
            format!(
                "The Codex account {:?} has no folder any more: sign in to it again, or remove it.",
                place.account
            ),
        ));
    }
    let (root, builtin) = (codex.root.clone(), codex.home.clone());
    let place_for = place.clone();
    let linked = tokio::task::spawn_blocking(move || match (root, builtin) {
        (Some(root), Some(builtin)) => share(&root, &builtin, &place_for),
        _ => Vec::new(),
    })
    .await
    .unwrap_or_default();
    if !linked.is_empty() {
        tracing::info!(account = %place.account, ?linked, "an added Codex account got the person's settings");
    }
    Ok(HomeResponse {
        account: place.account,
        builtin: false,
        codex_home: Some(folder.display().to_string()),
    })
}

/// Links in `place`'s folder to what [`SHARED`] names in `builtin` (D472), once
/// per account; and `config.toml`'s link taken back while the person's
/// keeps sign-ins out of `auth.json` (D473). Blocking. What was linked now.
pub fn share(root: &Path, builtin: &Path, place: &Place) -> Vec<String> {
    let Some(folder) = &place.folder else {
        return Vec::new();
    };
    let in_files = file::keeps_files(builtin);
    let config = folder.join("config.toml");
    if !in_files && links_to(&config, &builtin.join("config.toml")) {
        match std::fs::remove_file(&config) {
            Ok(()) => {
                tracing::info!(account = %place.account, "config.toml keeps sign-ins in the keyring now: its link is taken out of the account")
            }
            Err(error) => {
                tracing::warn!(account = %place.account, %error, "a link to config.toml could not be taken out")
            }
        }
    }
    let note = root.join(links_note(&place.account));
    if std::fs::symlink_metadata(&note).is_ok() {
        return Vec::new();
    }
    let mut linked = Vec::new();
    for name in SHARED {
        let (from, to) = (builtin.join(name), folder.join(name));
        if name == "config.toml" && !in_files {
            continue;
        }
        // Something of the account's own stays; nothing to link to, nothing.
        if std::fs::symlink_metadata(&to).is_ok() || std::fs::metadata(&from).is_err() {
            continue;
        }
        match link(&from, &to) {
            Ok(()) => linked.push(name.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                tracing::warn!(account = %place.account, %name, %error, "a link to the person's Codex settings could not be made");
            }
        }
    }
    let written = Linked {
        linked: linked.clone(),
        at_ms: crate::now_ms() as u64,
    };
    if let Err(error) = write_note(&note, &written) {
        // Asked again next time: what is linked already stays.
        tracing::warn!(account = %place.account, %error, "the note of an account's links could not be written");
    }
    linked
}

/// Whether `path` is a link to `target`.
fn links_to(path: &Path, target: &Path) -> bool {
    std::fs::read_link(path).is_ok_and(|to| to == target)
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

/// Windows has no sign-in here (D230), and a link needs a privilege.
#[cfg(not(unix))]
fn link(_from: &Path, _to: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("links are not made on this system"))
}

fn write_note(note: &Path, linked: &Linked) -> std::io::Result<()> {
    let text = serde_json::to_vec(linked).map_err(std::io::Error::other)?;
    let part = PathBuf::from(format!("{}.part", note.display()));
    std::fs::write(&part, text)?;
    std::fs::rename(&part, note)
}
