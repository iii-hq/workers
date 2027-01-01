//! Where each conversation's Claude Code runs: signed in as the account the
//! Chat shows for it (chat-harnesses H25).
//!
//! The tmux worker keeps one Claude Code sign-in per account. The global
//! account's is the slot's (`~/.claude`, what `claude` uses with
//! `CLAUDE_CONFIG_DIR` unset); every other account's is in a folder of its
//! own (`tmux::accounts::list` names it, `dir`). So a conversation runs on:
//!
//! - its account's folder, `CLAUDE_CONFIG_DIR=<dir>`, when the turn's
//!   account is pinned (the conversation's own, or its project's) and is not
//!   the global one;
//! - the worker's own folder otherwise (the global account, a pin to the
//!   account that is global now, or no account): `harness.config_dir`, else
//!   `~/.claude` as tmux's panes run on it, with the variable unset. A
//!   `harness.config_dir` of its own holds whatever sign-in it holds: the
//!   worker cannot say which account, so a usage limit there names none
//!   (`accounts.rs`).
//!
//! Every `claude` the worker runs for the conversation (`--bg`, `agents`,
//! `attach`, `stop`, `rm`, the folder-trust run) gets its folder, and so does
//! everything the worker reads of Claude Code's for it (its transcript, its
//! sub-agents, its context window). Claude Code's daemon is one per folder
//! (its sockets are in `/tmp/cc-daemon-<uid>/<sha256(folder)[..8]>`, its jobs
//! in `<folder>/jobs`): a background session is listed, attached, stopped and
//! removed only through the daemon of the folder it runs in, which the
//! worker keeps per conversation (`sessions.json`'s `config_dir`, and the
//! folder each launch was made in, [`crate::cli::sess::Launch::config_dir`]).
//!
//! The folder is decided anew at the start of each turn that types into
//! Claude Code (`ensure_claude`): the person may have picked another
//! account, the project's pin may have changed, or a switch of the global
//! account may have moved sign-ins (an account made global now lives in the
//! slot; the old global one, in its folder). When it differs from the one
//! Claude Code runs in, the idle background session ends there and the same
//! conversation goes on in the new folder: its transcript is copied there
//! unless both folders share it (`conversations` linked to `~/.claude`), the
//! old folder's daemon forgets the session, and the new one starts it with
//! every flag (`--resume <uuid> --settings …`), which keeps the Claude session
//! id in a daemon that never knew it. A session Claude Code is busy in
//! (working, or waiting on the person) is never stopped, for a move or for
//! another model: the turn types into it as it is, and the change waits for
//! a turn that finds it idle.
//!
//! A session another account started asks, once resumed in the new folder,
//! whether to copy it to the account signed in there (`owner.rs`): the
//! worker answers for the person, who chose that account, and follows the
//! copy. A session held by that question started nothing, so it is not busy.
//!
//! Nor is a session that only shows its account's usage limit: Claude Code
//! lists it as an `idle`, `blocked` job waiting on nothing, which is not
//! busy ([`bg::AgentRow::busy`]). So the move to the account the person
//! picked to go on happens at the next turn, rather than every message
//! going to the exhausted account again.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::accounts::{AccountError, AccountHome};
use crate::cli::accounts::{Failure, SessAccount};
use crate::cli::bg;
use crate::cli::config::{Config, home_dir};
use crate::cli::sess::Left;
use crate::cli::worker::{Worker, slug_for};

/// What a turn's start does with the conversation's background session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// It runs as the turn wants it: the turn types into it.
    Attach,
    /// It runs, but not as the turn wants it (in another folder, with
    /// another model, effort or setup), and Claude Code is busy in it: the
    /// turn types into it as it is, and the change waits for the next turn.
    Keep,
    /// It starts (stopped first if it runs), in the folder of the turn's
    /// account (moved there first if it ran elsewhere).
    Launch,
}

/// What a restart reads of Claude Code's daemon about a background session
/// ([`Worker::restart_look`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestartLook {
    /// Claude Code is busy in it ([`bg::AgentRow::busy`]), or the daemon
    /// could not say.
    pub busy: bool,
    /// Busy only because it waits on a dialog or a prompt
    /// ([`bg::AgentRow::only_waits`]), as its row says: never when the
    /// daemon could not say.
    pub only_waits: bool,
    /// The folder the daemon says it runs in.
    pub cwd: Option<String>,
    /// The daemon listed it, running: a row says what it does. Not listed
    /// (or no answer), nothing does.
    pub listed: bool,
    /// What it waits on is a permission prompt, as its row says
    /// ([`bg::AgentRow::waits_on_permission`]).
    pub on_permission: bool,
    /// The daemon answered (a row or none), in time.
    pub answered: bool,
}

/// The start for a session that `running` or not, `fits` the turn (its
/// folder, model, effort and setup) or not, which Claude Code says it is
/// `busy` in (asked only of one that runs and does not fit).
pub fn start_step(running: bool, fits: bool, busy: bool) -> Start {
    match (running, fits, busy) {
        (true, true, _) => Start::Attach,
        (true, false, true) => Start::Keep,
        _ => Start::Launch,
    }
}

/// `text` as one POSIX shell word: as it is when it holds only characters no
/// shell treats specially, else in single quotes (tmux's `shell_quote`).
pub(crate) fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:@%+,-=".contains(c))
        && !text.starts_with('=');
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The command that opens background session `bg` in a terminal: `claude
/// attach <id>` through the daemon of `env_dir`, the `CLAUDE_CONFIG_DIR`
/// the session's `claude` runs with (none: the slot's).
pub fn attach_command(env_dir: Option<&Path>, bg: &str) -> String {
    // The id comes from the daemon's listing: one word, whatever it holds.
    let bg = shell_word(bg);
    match env_dir {
        Some(dir) => format!(
            "env CLAUDE_CONFIG_DIR={} claude attach {bg}",
            shell_word(&dir.to_string_lossy())
        ),
        None => format!("claude attach {bg}"),
    }
}

/// How young a clone is "fresh" (contract §2).
pub const FRESH_CLONE_MS: u64 = 60 * 60 * 1000;
/// The most characters of one MCP server's name a trust card shows, and of
/// all of them (the rest: "and N more"): the card stays far under the
/// harness's 16 KiB whatever `.mcp.json` holds.
const MCP_NAME_MAX: usize = 64;
const MCP_NAMES_MAX: usize = 600;

/// Text a folder wrote, as a trust card shows it: one line, no control,
/// bidi or invisible character, at most `max` characters.
fn shown(text: &str, max: usize) -> String {
    crate::cli::js::clip(&crate::cli::labels::sanitize(text, false), max)
}

/// MCP server names as a trust card lists them ([`MCP_NAMES_MAX`]).
fn mcp_names(names: &[String]) -> String {
    let mut out = String::new();
    for (n, name) in names.iter().enumerate() {
        let name = shown(name, MCP_NAME_MAX);
        if !out.is_empty() && out.chars().count() + name.chars().count() + 2 > MCP_NAMES_MAX {
            return format!("{out} and {} more", names.len() - n);
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&name);
    }
    out
}

/// What a folder sets up for Claude Code (contract §2's `found`): hooks in
/// its settings files, MCP servers in `.mcp.json`, a `CLAUDE.md`.
pub fn trust_found(dir: &Path) -> Vec<serde_json::Value> {
    let read = |rel: &str| -> Option<serde_json::Value> {
        serde_json::from_slice(&std::fs::read(dir.join(rel)).ok()?).ok()
    };
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let mut out = Vec::new();
    for rel in [".claude/settings.json", ".claude/settings.local.json"] {
        let Some(settings) = read(rel) else {
            continue;
        };
        let hooks: usize = settings["hooks"]
            .as_object()
            .into_iter()
            .flat_map(|events| events.values())
            .flat_map(|groups| groups.as_array().cloned().unwrap_or_default())
            .map(|group| group["hooks"].as_array().map_or(0, Vec::len))
            .sum();
        let what = if hooks > 0 {
            plural(hooks, "hook", "hooks")
        } else {
            "settings, no hooks".into()
        };
        out.push(serde_json::json!({ "file": rel, "what": what }));
    }
    if let Some(mcp) = read(".mcp.json") {
        let names: Vec<String> = mcp["mcpServers"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let what = format!(
            "{}{}",
            plural(names.len(), "MCP server", "MCP servers"),
            if names.is_empty() {
                String::new()
            } else {
                format!(": {}", mcp_names(&names))
            }
        );
        out.push(serde_json::json!({ "file": ".mcp.json", "what": what }));
    }
    if dir.join("CLAUDE.md").is_file() {
        out.push(serde_json::json!({ "file": "CLAUDE.md", "what": "instructions for Claude" }));
    }
    out
}

/// `origin`'s host and path in a git config (`github.com/acme/web`).
fn origin_remote(config: &str) -> Option<String> {
    let mut in_origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line.replace(' ', "") == "[remote\"origin\"]";
            continue;
        }
        if !in_origin {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "url" {
            continue;
        }
        let url = value.trim();
        let rest = match url.split_once("://") {
            Some((_, rest)) => rest.to_string(),
            // scp-like: git@github.com:acme/web.git
            None => url.replacen(':', "/", 1),
        };
        let rest = rest.rsplit_once('@').map_or(rest.as_str(), |(_, r)| r);
        let rest = rest.trim_end_matches('/');
        let rest = rest.strip_suffix(".git").unwrap_or(rest);
        // Written by whoever made the clone: shown, never trusted.
        let rest = shown(rest, 200);
        return (!rest.is_empty()).then_some(rest);
    }
    None
}

/// `{cloned_ms, remote}` when the folder is a git clone younger than
/// [`FRESH_CLONE_MS`] (its `.git`'s birth, else its `config`'s last change).
pub fn fresh_clone(dir: &Path, now: u64) -> Option<serde_json::Value> {
    let git = dir.join(".git");
    let meta = std::fs::metadata(&git).ok()?;
    let born = meta
        .created()
        .or_else(|_| std::fs::metadata(git.join("config")).and_then(|m| m.modified()))
        .ok()?;
    let cloned_ms = born.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
    if now.saturating_sub(cloned_ms) > FRESH_CLONE_MS {
        return None;
    }
    let remote = std::fs::read_to_string(git.join("config"))
        .ok()
        .and_then(|c| origin_remote(&c));
    Some(serde_json::json!({ "cloned_ms": cloned_ms, "remote": remote }))
}

/// The `trust` object of a folder's trust card (contract §2).
pub fn trust_object(cwd: &str, outside_projects: bool, now: u64) -> serde_json::Value {
    let dir = Path::new(cwd);
    let ctx = crate::cli::labels::LabelCtx {
        cwd: None,
        home: home_dir().map(|h| h.to_string_lossy().into_owned()),
    };
    let fresh = fresh_clone(dir, now);
    let mut marks = vec![serde_json::json!({
        "mark": "folder_trust", "tone": "caution",
        "text": "Trusting lets Claude Code run what this folder sets up.",
    })];
    if let Some(fresh) = &fresh {
        let text = if outside_projects {
            "New here, and outside your projects".to_string()
        } else {
            match fresh["remote"].as_str() {
                Some(remote) => format!("New here: cloned from {remote} within the hour."),
                None => "New here: cloned within the hour.".into(),
            }
        };
        marks.insert(
            0,
            serde_json::json!({ "mark": "fresh_clone", "tone": "danger", "text": text }),
        );
    }
    serde_json::json!({
        "v": 2,
        "path": cwd,
        "display": crate::cli::labels::sanitize(&crate::cli::labels::request_path(cwd, &ctx), false),
        "first_time": true,
        "fresh_clone": fresh,
        "outside_projects": outside_projects,
        "found": trust_found(dir),
        "risk": { "level": "high", "marks": marks },
        "choices": [
            { "id": "trust", "label": crate::cli::ask::TRUST, "kind": "trust" },
            { "id": "dont_trust", "label": crate::cli::ask::DONT_TRUST, "kind": "dont_trust" },
        ],
    })
}

/// Whether `cwd` is under none of `roots` (absolute folders), both as the
/// file system reaches them (`..` folded, symbolic links followed): a
/// folder beside a project reached through it is outside. A `cwd` that
/// cannot be resolved is outside; a root that cannot be, holds nothing.
pub fn outside_all(cwd: &str, roots: &[String]) -> bool {
    let Some(cwd) = crate::cli::permission::resolve(cwd) else {
        return true;
    };
    !roots
        .iter()
        .filter(|r| !r.is_empty())
        .filter_map(|r| crate::cli::permission::resolve(r))
        .any(|r| cwd.starts_with(r))
}

/// Whether `dir` is the slot, `~/.claude`: never named in
/// `CLAUDE_CONFIG_DIR` (Claude Code would keep `.claude.json` inside it).
pub(crate) fn is_slot(dir: &Path) -> bool {
    home_dir().is_some_and(|home| {
        let slot = home.join(".claude");
        let clean = |p: &Path| p.components().collect::<PathBuf>();
        clean(dir) == clean(&slot)
            || matches!(
                (std::fs::canonicalize(dir), std::fs::canonicalize(&slot)),
                (Ok(a), Ok(b)) if a == b
            )
    })
}

/// The folder Claude Code runs in for an account whose sign-in is at
/// `home`: `None` for the slot (the global account's), else its own.
pub(crate) fn sign_in_folder(home: &crate::accounts::AccountHome) -> Option<PathBuf> {
    match home {
        crate::accounts::AccountHome::Global => None,
        crate::accounts::AccountHome::Folder(dir) => (!is_slot(dir)).then(|| dir.clone()),
    }
}

/// Claude Code's transcript of session `uuid` under the config folder
/// `dir`: `projects/<cwd's folder>/<uuid>.jsonl`, else in any project folder.
fn find_transcript(dir: &Path, cwd: &str, uuid: &str) -> Option<PathBuf> {
    crate::cli::worker::transcript_file(dir, cwd, uuid).filter(|p| p.is_file())
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// How a copy of a file in the folder a conversation moves to relates to
/// the one it moves from.
#[derive(Debug, PartialEq, Eq)]
enum Relation {
    /// No copy there.
    Missing,
    /// The copy there is where this one started (a prefix of it): replacing
    /// it loses nothing.
    Older,
    /// The copy there holds all of this one, and maybe more (the
    /// conversation went on there): it stays.
    Holds,
    /// Each has lines the other lacks (a `claude --resume` in that folder, a
    /// worker that forgot the folder, or Claude Code rewriting old lines in
    /// place): it is set aside, never overwritten.
    Diverged,
}

/// Whether the file `short` is the start of the file `long`, byte for byte.
fn prefix_of(short: &Path, long: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let (mut a, mut b) = (std::fs::File::open(short)?, std::fs::File::open(long)?);
    if a.metadata()?.len() > b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

fn relation(from: &Path, to: &Path) -> std::io::Result<Relation> {
    match std::fs::symlink_metadata(to) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Relation::Missing),
        Err(error) => return Err(error),
        Ok(meta) if !meta.is_file() => return Ok(Relation::Diverged),
        Ok(_) => {}
    }
    Ok(if prefix_of(from, to)? {
        Relation::Holds
    } else if prefix_of(to, from)? {
        Relation::Older
    } else {
        Relation::Diverged
    })
}

/// Copies `from` over `to` through a temporary file beside it.
fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let folder = to.parent().unwrap_or(Path::new("."));
    let temp = folder.join(format!(
        ".{}.{}.tmp",
        to.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        uuid::Uuid::new_v4().simple()
    ));
    let copied = std::fs::copy(from, &temp).and_then(|_| std::fs::rename(&temp, to));
    if copied.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    copied.map(|_| ())
}

/// Renames `path` to `<name>.diverged-<ms>` beside it (a name Claude Code
/// does not take for a conversation), and says where it went.
fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    let mut aside = path.with_file_name(format!("{name}.diverged-{}", crate::now_ms()));
    let mut n = 1;
    while std::fs::symlink_metadata(&aside).is_ok() {
        aside = path.with_file_name(format!("{name}.diverged-{}-{n}", crate::now_ms()));
        n += 1;
    }
    std::fs::rename(path, &aside)?;
    Ok(aside)
}

/// Makes `to` hold what `from` holds, losing nothing either had: copied when
/// `to` is missing or older, left when it holds all of `from`, and copied
/// after setting `to` aside when the two went different ways (its new name
/// added to `aside`). Whether `to` was left as it was.
fn carry(from: &Path, to: &Path, aside: &mut Vec<PathBuf>) -> std::io::Result<bool> {
    match relation(from, to)? {
        Relation::Holds => return Ok(true),
        Relation::Missing | Relation::Older => {}
        Relation::Diverged => aside.push(set_aside(to)?),
    }
    copy_file(from, to)?;
    Ok(false)
}

/// Carries the files under `from` into `to`, keeping its layout. Links are
/// not followed.
fn carry_tree(from: &Path, to: &Path, aside: &mut Vec<PathBuf>) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            carry_tree(&entry.path(), &target, aside)?;
        } else if kind.is_file() {
            carry(&entry.path(), &target, aside)?;
        }
    }
    Ok(())
}

/// What [`share_transcript`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Shared {
    /// Both folders see the same file (they share `projects`).
    Same,
    /// Copied there. `set_aside`: the copies there that went another way,
    /// kept beside under another name (`<name>.diverged-<ms>`).
    Copied { set_aside: Vec<PathBuf> },
    /// The folder already holds the whole conversation, and maybe more (it
    /// went on there): it goes on from that copy.
    Kept { set_aside: Vec<PathBuf> },
    /// No transcript yet: there is no conversation to carry over.
    Nothing,
}

/// Makes the config folder `to_dir` see session `uuid`'s conversation, which
/// lives under `from_dir`: `<uuid>.jsonl` and its `<uuid>/` folder
/// (sub-agents, tool results) in the same project folder there, unless it
/// is already the same file. Nothing either folder had is lost: a copy
/// there that holds all of this one stays, and one that went another way is
/// set aside before this one takes its place.
pub fn share_transcript(
    from_dir: &Path,
    to_dir: &Path,
    cwd: &str,
    uuid: &str,
) -> Result<Shared, String> {
    let Some(source) = find_transcript(from_dir, cwd, uuid) else {
        return Ok(Shared::Nothing);
    };
    let project = source
        .parent()
        .and_then(Path::file_name)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(slug_for(cwd)));
    let folder = to_dir.join("projects").join(project);
    let target = folder.join(format!("{uuid}.jsonl"));
    if same_file(&source, &target) {
        return Ok(Shared::Same);
    }
    let fail = |error: std::io::Error| {
        format!(
            "the conversation could not be copied to {} ({error})",
            to_dir.display()
        )
    };
    std::fs::create_dir_all(&folder).map_err(fail)?;
    let mut set_aside = Vec::new();
    let kept = carry(&source, &target, &mut set_aside).map_err(fail)?;
    let sibling = source.with_extension("");
    if sibling.is_dir() {
        carry_tree(&sibling, &folder.join(uuid), &mut set_aside).map_err(fail)?;
    }
    Ok(if kept {
        Shared::Kept { set_aside }
    } else {
        Shared::Copied { set_aside }
    })
}

impl Worker {
    /// The configuration of the folder the conversation `id` runs in.
    pub fn claude_config(&self, id: &str) -> Config {
        self.config
            .on(self.with(id, |s| s.config_dir.clone()).flatten().as_deref())
    }

    /// The folder the conversation's account runs in now: `None` for the
    /// worker's own (no account, the global one, or a pin to the account
    /// that is global now), else the pinned account's folder, as tmux names
    /// it. An account tmux does not know, or one signed out, has no folder:
    /// its failure, which the caller records for the turn that asked
    /// ([`Worker::keep_failure`]): the turn then fails with it, as a request
    /// the proxy could not sign would. Nothing of the session changes here.
    pub async fn account_folder(&self, id: &str) -> Result<Option<PathBuf>, Failure> {
        self.account_place(id).await.map(|(dir, _)| dir)
    }

    /// [`Self::account_folder`], with the pinned account whose folder it is
    /// (none for the worker's own): the account in use once Claude Code
    /// starts there (`in_use.rs`).
    pub async fn account_place(
        &self,
        id: &str,
    ) -> Result<(Option<PathBuf>, Option<String>), Failure> {
        let Some(account) = self
            .with(id, |s| s.account.clone())
            .flatten()
            .filter(SessAccount::pinned)
        else {
            return Ok((None, None));
        };
        match self.accounts.home(&account.id).await {
            Ok(AccountHome::Global) => Ok((None, None)),
            Ok(AccountHome::Folder(dir)) if is_slot(&dir) => Ok((None, None)),
            Ok(AccountHome::Folder(dir)) => Ok((Some(dir), Some(account.id.clone()))),
            Err(error) => {
                let message = error.message();
                tracing::warn!(session = %id, account = %account.id, %message, "the conversation's Claude Code account has no folder to run in");
                Err(Failure::Account {
                    account: account.id.clone(),
                    unknown: matches!(error, AccountError::UnknownAccount(_)),
                    message,
                })
            }
        }
    }

    /// Records `failure` for the turn `turn_id` of conversation `id`, which
    /// then ends on it: only while that turn is the running one, checked in
    /// the same look at the session as the write (a turn that replaced it
    /// meanwhile never ends on another's failure), and only over a failure
    /// that says less ([`Failure::yields_to`]).
    pub(crate) fn keep_failure(&self, id: &str, turn_id: Option<&str>, failure: Failure) {
        let Some(turn_id) = turn_id else {
            return;
        };
        self.with(id, |s| {
            if s.turn.as_ref().is_some_and(|t| t.id == turn_id)
                && s.failure.as_ref().is_none_or(|old| old.yields_to(&failure))
            {
                s.failure = Some(failure);
            }
        });
    }

    /// Whether Claude Code is busy in the background session `bg` (in the
    /// folder of `config`): working on a turn of its own, or waiting on the
    /// person (a question, a permission, a dialog: [`bg::AgentRow::busy`]).
    /// A listing that fails, or lists it in a row that cannot be read, says
    /// it is: a restart waits rather than stop a session that may be busy.
    pub async fn claude_busy(&self, config: &Config, bg: &str) -> bool {
        self.restart_look(config, bg).await.busy
    }

    /// [`Self::claude_busy`], whether that is only a dialog or a prompt it
    /// waits on, and the folder the daemon says the session runs in (its
    /// row's `cwd`: a worktree it entered, say), for what a restart forgets
    /// afterwards (`bg::rm_safely`): one listing, asked now.
    pub async fn restart_look(&self, config: &Config, bg: &str) -> RestartLook {
        self.restart_look_within(config, bg, None).await
    }

    /// [`Self::restart_look`] with the listing bounded by `limit` (`None`:
    /// as long as one `claude agents` may take): one that does not answer
    /// in time reads as busy.
    pub async fn restart_look_within(
        &self,
        config: &Config,
        bg: &str,
        limit: Option<std::time::Duration>,
    ) -> RestartLook {
        let listed = match limit {
            Some(limit) => bg::find_strict_within(config, bg, limit).await,
            None => bg::find_strict(config, bg).await,
        };
        match listed {
            Ok(Some(row)) => RestartLook {
                busy: row.busy(),
                only_waits: row.only_waits(),
                on_permission: row.waits_on_permission(),
                cwd: row.cwd,
                listed: true,
                answered: true,
            },
            Ok(None) => RestartLook {
                answered: true,
                ..RestartLook::default()
            },
            Err(error) => {
                tracing::warn!(%error, bg, "the daemon could not say whether Claude Code is busy: the restart waits");
                RestartLook {
                    busy: true,
                    ..RestartLook::default()
                }
            }
        }
    }

    /// The sub-agents (Claude Code's Agent tool) of the conversation `id`
    /// that still run: a restart of its Claude Code would cut their work.
    /// One counts while it shows life: its transcript written within
    /// [`SUBAGENT_QUIET_MS`]. One quiet for longer (a sub-agent whose end
    /// the worker missed, say) no longer holds a restart.
    pub fn running_subagents(&self, id: &str) -> usize {
        let children: Vec<String> = self
            .with(id, |s| s.children.iter().map(|(_, c)| c.clone()).collect())
            .unwrap_or_default();
        let now = crate::cli::util::now_ms();
        children
            .iter()
            .filter(|cid| self.with(cid, |c| c.ready && !c.done) == Some(true))
            .filter(|cid| {
                let written = self
                    .jsonl_path(cid)
                    .as_deref()
                    .and_then(crate::cli::subagents::modified_ms);
                let alive = written.is_some_and(|at| now.saturating_sub(at) < SUBAGENT_QUIET_MS);
                if !alive {
                    tracing::info!(
                        session = %id, subagent = %cid, quiet_ms = ?written.map(|at| now.saturating_sub(at)),
                        "a sub-agent that has not written for a while no longer holds a restart"
                    );
                }
                alive
            })
            .count()
    }

    /// The transcript `bg::rm_safely` reads for the conversation `id`: none
    /// when nothing started yet; an error when one started and its
    /// transcript cannot be found (nothing is known then).
    pub fn transcript_for_rm(&self, id: &str) -> Result<Option<PathBuf>, String> {
        let started = self
            .with(id, |s| s.started && s.claude_session_id.is_some())
            .unwrap_or(false);
        match self.jsonl_path(id) {
            Some(path) => Ok(Some(path)),
            None if started => Err("its transcript cannot be found".into()),
            None => Ok(None),
        }
    }

    /// Forgets the ended background session `bg` of the conversation `id`
    /// in the daemon of `config`'s folder, as [`bg::rm_safely`] allows:
    /// never one that may still run or has a worktree of its own (`ran_in`:
    /// the folder its row named while it ran), nor one anything about is
    /// unknown. Answers whether the daemon no longer knows it (forgotten,
    /// or never listed there): then the conversation's launch record is
    /// marked forgotten in the same look ([`crate::cli::sess::Launch::forget`]),
    /// so whatever stops its next start, the one after passes every flag.
    pub async fn forget_bg(
        self: &Arc<Self>,
        id: &str,
        config: &Config,
        bg: &str,
        ran_in: Option<&str>,
    ) -> bool {
        let Some(cwd) = self.with(id, |s| s.cwd.clone()) else {
            return false;
        };
        let left = |why: &str| {
            tracing::warn!(session = %id, bg, folder = %config.config_dir.display(), %why, "the background session is left in the daemon's list: claude rm could delete what it holds (remove it by hand with claude rm)");
        };
        let forgot = match self.transcript_for_rm(id) {
            Ok(transcript) => bg::rm_safely(config, bg, &cwd, ran_in, transcript.as_deref()).await,
            // Nothing to keep where the daemon does not list it.
            Err(why) => match bg::find_strict_all(config, bg).await {
                Ok(None) => Ok(bg::Forgot::NotListed),
                _ => Ok(bg::Forgot::Kept(why)),
            },
        };
        let gone = match forgot {
            Ok(bg::Forgot::Removed) => true,
            Ok(bg::Forgot::NotListed) => {
                // Never known there (a new folder), or forgotten already.
                tracing::debug!(session = %id, bg, folder = %config.config_dir.display(), "the daemon does not list the background session: nothing to forget there");
                true
            }
            Ok(bg::Forgot::Kept(why)) => {
                left(&why);
                false
            }
            Err(error) => {
                tracing::warn!(%error, bg, "forgetting the background session failed");
                false
            }
        };
        let session = Left {
            folder: config.config_dir.clone(),
            bg: bg.to_string(),
        };
        let marked = self.with(id, |s| {
            s.left.retain(|l| *l != session);
            if !gone {
                s.left.push(session);
            } else if s.bg.as_deref() == Some(bg)
                && let Some(launch) = s.launch.as_mut()
            {
                launch.forget();
            }
        });
        if marked.is_some() {
            self.save_state();
        }
        gone
    }

    /// Waits until the daemon of `config`'s folder no longer runs the
    /// background session `bg` (just stopped, or found ended); an error when
    /// it still does, or cannot say: started in another folder too, the
    /// conversation would go on twice.
    pub(crate) async fn ended_in(&self, config: &Config, bg: &str) -> Result<(), String> {
        let mut last = String::new();
        for attempt in 0..ENDED_CHECKS {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(ENDED_PAUSE_MS)).await;
            }
            // Strict: a row about it that cannot be read is no proof it ended.
            match bg::find_strict(config, bg).await {
                Ok(None) => return Ok(()),
                Ok(Some(_)) => last = "it still runs there".into(),
                Err(error) => last = format!("{error:#}"),
            }
        }
        Err(format!(
            "the background session {bg} could not be moved out of {} ({last})",
            config.config_dir.display()
        ))
    }

    /// Moves the conversation `id`, whose background session `from` ran in
    /// (stopped by now), to the folder `to`. In this order, so that a step
    /// that fails leaves it where it was, to be moved again at the next turn:
    /// the old folder's daemon must no longer run the session; the
    /// transcript is carried there unless both share it ([`share_transcript`]);
    /// the old folder's daemon forgets the session (started there again
    /// later, it would start a copy under another id), and so does the new
    /// one's if it knew it from an earlier stay; and the conversation is the
    /// new folder's from then on, so the launch that follows starts it there.
    pub async fn move_folder(
        self: &Arc<Self>,
        id: &str,
        from: &Config,
        to: Option<&Path>,
        ran_in: Option<&str>,
    ) -> Result<(), String> {
        let Some(bg_id) = self.with(id, |s| s.bg.clone()) else {
            return Err("conversation gone".into());
        };
        if let Some(bg_id) = &bg_id {
            self.ended_in(from, bg_id).await?;
        }
        self.move_ended(id, from, to, ran_in).await
    }

    /// [`Self::move_folder`] once the old folder's daemon said the session
    /// ended: carries the transcript, has the daemons forget the session,
    /// and makes the conversation the new folder's.
    pub(crate) async fn move_ended(
        self: &Arc<Self>,
        id: &str,
        from: &Config,
        to: Option<&Path>,
        ran_in: Option<&str>,
    ) -> Result<(), String> {
        let Some((bg_id, claude, cwd)) = self.with(id, |s| {
            (s.bg.clone(), s.claude_session_id.clone(), s.cwd.clone())
        }) else {
            return Err("conversation gone".into());
        };
        let target = self.config.on(to);
        if let Some(uuid) = claude.clone() {
            let (from_dir, to_dir) = (from.config_dir.clone(), target.config_dir.clone());
            let shared = tokio::task::spawn_blocking(move || {
                share_transcript(&from_dir, &to_dir, &cwd, &uuid)
            })
            .await
            .map_err(|error| format!("copying the conversation failed ({error})"))??;
            match &shared {
                Shared::Copied { set_aside } | Shared::Kept { set_aside }
                    if !set_aside.is_empty() =>
                {
                    tracing::warn!(session = %id, ?set_aside, "the new folder had another copy of the conversation, set aside")
                }
                _ => {}
            }
            tracing::info!(session = %id, ?shared, "the conversation's transcript in its new folder");
        }
        if let Some(bg_id) = &bg_id {
            // Each as `claude rm` may: a daemon that still knows it starts a
            // copy there (a new id), as for another model.
            for config in [from, &target] {
                self.forget_bg(id, config, bg_id, ran_in).await;
            }
        }
        self.with(id, |s| s.config_dir = to.map(Path::to_path_buf));
        self.save_state();
        if bg_id.is_none() && claude.is_none() {
            // A new conversation: nothing ran anywhere yet.
            tracing::info!(
                session = %id,
                folder = %target.config_dir.display(),
                "Claude Code runs in the folder of the conversation's account"
            );
        } else {
            tracing::info!(
                session = %id,
                from = %from.config_dir.display(),
                to = %target.config_dir.display(),
                "Claude Code moves to the folder of the conversation's account"
            );
        }
        Ok(())
    }
}

/// How long a sub-agent may go without writing its transcript and still
/// hold a restart of its Claude Code ([`Worker::running_subagents`]).
pub const SUBAGENT_QUIET_MS: u64 = 10 * 60 * 1000;

/// Whether the daemon of `config`'s folder still lists the background
/// session `bg` (after a stop that failed), asked again a few times within
/// `budget`, as a stop may take a moment to show: `Some(false)` once it is
/// gone, `Some(true)` when the last answer listed it, None when the daemon
/// did not answer by then.
pub(crate) async fn listed_within(
    config: &Config,
    bg: &str,
    budget: std::time::Duration,
) -> Option<bool> {
    listed_by(budget, bg, |left| bg::find_strict_within(config, bg, left)).await
}

/// [`listed_within`], asking with `find` (given what is left of `budget`).
async fn listed_by<T, E, F, Fut>(budget: std::time::Duration, bg: &str, mut find: F) -> Option<bool>
where
    E: std::fmt::Display,
    F: FnMut(std::time::Duration) -> Fut,
    Fut: std::future::Future<Output = Result<Option<T>, E>>,
{
    let until = std::time::Instant::now() + budget;
    let left = || until.saturating_duration_since(std::time::Instant::now());
    let mut listed = None;
    while !left().is_zero() {
        let found = find(left()).await;
        // Read after the budget (its output decoded late): it says nothing,
        // and the last answer in time stands.
        if left().is_zero() {
            break;
        }
        match found {
            Ok(None) => return Some(false),
            Ok(Some(_)) => listed = Some(true),
            Err(error) => {
                tracing::debug!(%bg, %error, "the daemon could not say whether the session ended")
            }
        }
        tokio::time::sleep(left().min(std::time::Duration::from_millis(ENDED_PAUSE_MS))).await;
    }
    listed
}

/// How often, and how far apart, a move asks whether the session it
/// stopped has ended.
const ENDED_CHECKS: u32 = if cfg!(test) { 2 } else { 10 };
const ENDED_PAUSE_MS: u64 = if cfg!(test) { 10 } else { 300 };

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a daemon answer read after the budget (its output decoded
    // late) confirming that a session ended, or that it still runs: it says
    // nothing, and the last answer in time stands (PR #2313 review).
    #[tokio::test]
    async fn a_daemon_answer_read_after_the_budget_says_nothing() {
        let budget = std::time::Duration::from_millis(200);
        let late = std::time::Duration::from_millis(400);
        // Listed in time, then gone only after the budget.
        let mut asked = 0;
        let listed = listed_by(budget, "fake1234", |_| {
            asked += 1;
            let first = asked == 1;
            async move {
                if !first {
                    tokio::time::sleep(late).await;
                }
                Ok::<_, String>(first.then_some(()))
            }
        })
        .await;
        assert_eq!(listed, Some(true));
        // No answer in time at all, then gone.
        let unknown = listed_by(budget, "fake1234", |_| async move {
            tokio::time::sleep(late).await;
            Ok::<Option<()>, String>(None)
        })
        .await;
        assert_eq!(unknown, None);
        // Gone in time.
        let gone = listed_by(budget, "fake1234", |_| async {
            Ok::<Option<()>, String>(None)
        })
        .await;
        assert_eq!(gone, Some(false));
    }

    #[test]
    fn a_busy_session_is_never_restarted() {
        // As the turn wants it: typed into.
        assert_eq!(start_step(true, true, false), Start::Attach);
        assert_eq!(start_step(true, true, true), Start::Attach);
        // Another folder, model, effort or setup: restarted when idle, kept
        // as it is while Claude Code works or waits on the person.
        assert_eq!(start_step(true, false, false), Start::Launch);
        assert_eq!(start_step(true, false, true), Start::Keep);
        // Not running: started.
        assert_eq!(start_step(false, false, false), Start::Launch);
        assert_eq!(start_step(false, true, false), Start::Launch);
    }

    #[test]
    fn the_attach_command_names_the_sessions_folder() {
        assert_eq!(attach_command(None, "ab12cd34"), "claude attach ab12cd34");
        assert_eq!(
            attach_command(
                Some(Path::new("/home/dev/.local/share/iii/claude-accounts/work")),
                "ab12cd34"
            ),
            "env CLAUDE_CONFIG_DIR=/home/dev/.local/share/iii/claude-accounts/work claude attach ab12cd34"
        );
        assert_eq!(
            attach_command(Some(Path::new("/Users/Me/My Accounts/x")), "ab"),
            "env CLAUDE_CONFIG_DIR='/Users/Me/My Accounts/x' claude attach ab"
        );
        // Prevents: an id with shell syntax run as a command when the person
        // pastes the line.
        assert_eq!(
            attach_command(None, "ab; rm -rf ~"),
            "claude attach 'ab; rm -rf ~'"
        );
        assert_eq!(
            attach_command(None, "it's$(x)"),
            r"claude attach 'it'\''s$(x)'"
        );
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    /// The files in `folder` set aside by a move.
    fn diverged(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".diverged-"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_transcript_is_copied_unless_both_folders_share_it() {
        let root = tempfile::tempdir().unwrap();
        let (slot, work) = (root.path().join("slot"), root.path().join("work"));
        let cwd = "/home/dev/app";
        let project = slot.join("projects").join(slug_for(cwd));
        write(&project.join("s1.jsonl"), "{\"a\":1}\n{\"b\":2}\n");
        write(&project.join("s1/subagents/agent-x.jsonl"), "{\"c\":3}\n");
        write(&project.join("s1/tool-results/t.txt"), "out");

        // Copied, with its folder, into the same project folder.
        assert_eq!(
            share_transcript(&slot, &work, cwd, "s1"),
            Ok(Shared::Copied { set_aside: vec![] })
        );
        let copied = work.join("projects").join(slug_for(cwd));
        assert_eq!(read(&copied.join("s1.jsonl")), "{\"a\":1}\n{\"b\":2}\n");
        assert!(copied.join("s1/subagents/agent-x.jsonl").is_file());
        assert!(copied.join("s1/tool-results/t.txt").is_file());

        // The conversation went on there: copied back over the copy it
        // started from.
        write(
            &copied.join("s1.jsonl"),
            "{\"a\":1}\n{\"b\":2}\n{\"d\":4}\n",
        );
        assert_eq!(
            share_transcript(&work, &slot, cwd, "s1"),
            Ok(Shared::Copied { set_aside: vec![] })
        );
        assert!(read(&project.join("s1.jsonl")).ends_with("{\"d\":4}\n"));

        // Folders that share `projects` (a link to the slot's): nothing to copy.
        let shared = root.path().join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        std::os::unix::fs::symlink(slot.join("projects"), shared.join("projects")).unwrap();
        assert_eq!(
            share_transcript(&slot, &shared, cwd, "s1"),
            Ok(Shared::Same)
        );

        // No transcript yet: nothing to carry over.
        assert_eq!(
            share_transcript(&slot, &work, cwd, "none"),
            Ok(Shared::Nothing)
        );
    }

    #[test]
    fn a_move_never_loses_a_line_either_folder_had() {
        let root = tempfile::tempdir().unwrap();
        let (slot, work) = (root.path().join("slot"), root.path().join("work"));
        let cwd = "/home/dev/app";
        let here = slot.join("projects").join(slug_for(cwd));
        let there = work.join("projects").join(slug_for(cwd));

        // The copy there holds all of this one and more (it went on there):
        // it stays, and the conversation goes on from it.
        write(&here.join("s1.jsonl"), "{\"a\":1}\n");
        write(&there.join("s1.jsonl"), "{\"a\":1}\n{\"b\":2}\n");
        assert_eq!(
            share_transcript(&slot, &work, cwd, "s1"),
            Ok(Shared::Kept { set_aside: vec![] })
        );
        assert_eq!(read(&there.join("s1.jsonl")), "{\"a\":1}\n{\"b\":2}\n");

        // Each went another way, the one there even longer (a `claude
        // --resume` there, or Claude Code rewriting an old line here): the
        // one there is set aside, whole, and this one takes its place.
        write(&here.join("s2.jsonl"), "{\"a\":1}\n{\"here\":2}\n");
        write(
            &there.join("s2.jsonl"),
            "{\"a\":1}\n{\"there\":2}\n{\"there\":3}\n",
        );
        write(&here.join("s2/subagents/agent-x.jsonl"), "{\"x\":1}\n");
        write(&there.join("s2/subagents/agent-x.jsonl"), "{\"y\":1}\n");
        let Ok(Shared::Copied { set_aside }) = share_transcript(&slot, &work, cwd, "s2") else {
            panic!("not copied");
        };
        assert_eq!(set_aside.len(), 2, "{set_aside:?}");
        assert_eq!(read(&there.join("s2.jsonl")), "{\"a\":1}\n{\"here\":2}\n");
        let aside = diverged(&there);
        assert_eq!(aside.len(), 1, "{aside:?}");
        assert!(aside[0].starts_with("s2.jsonl.diverged-"));
        assert_eq!(
            read(&there.join(&aside[0])),
            "{\"a\":1}\n{\"there\":2}\n{\"there\":3}\n"
        );
        assert_eq!(
            read(&there.join("s2/subagents/agent-x.jsonl")),
            "{\"x\":1}\n"
        );
        assert_eq!(diverged(&there.join("s2/subagents")).len(), 1);

        // Shorter and different there: set aside too, never overwritten.
        write(&here.join("s3.jsonl"), "{\"a\":1}\n{\"b\":2}\n");
        write(&there.join("s3.jsonl"), "{\"z\":1}\n");
        let Ok(Shared::Copied { set_aside }) = share_transcript(&slot, &work, cwd, "s3") else {
            panic!("not copied");
        };
        assert_eq!(set_aside.len(), 1);
        assert_eq!(read(&set_aside[0]), "{\"z\":1}\n");
    }

    fn fake_worker(root: &Path, listing: &str) -> Arc<Worker> {
        use std::os::unix::fs::PermissionsExt;
        let bin = root.join("claude");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"${{CLAUDE_CONFIG_DIR:--}} $*\" >> '{}'\nall=\"${{CLAUDE_CONFIG_DIR:-{}}}/listed-all\"\ncase \"$1\" in agents) if [ \"$3\" = --all ] && [ -e \"$all\" ]; then cat \"$all\"; else echo '{listing}'; fi ;; attach) printf '\\342\\235\\257 \\n'; sleep 5 ;; esac\n",
                root.join("calls").display(),
                root.join("slot").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = Config {
            claude_bin: bin,
            claude_args: Vec::new(),
            config_dir: root.join("slot"),
            config_dir_env: None,
            state_dir: root.join("state"),
            stream: true,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
            engine_url: None,
            models: Vec::new(),
        };
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let engine = crate::accounts::testing::FakeEngine::new(|id, _| match id {
            // No tmux on this engine: the account a notice names is left
            // out (`in_use.rs`).
            crate::accounts::ACCOUNTS_LIST_FN => {
                Err(crate::accounts::testing::tmux_error("function_not_found"))
            }
            other => panic!("unexpected {other}"),
        });
        Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(crate::accounts::TmuxAccounts::new(engine)),
        )
    }

    /// The daemon of `folder` lists `ab12cd34`, of the conversation in
    /// `cwd`, as ended (`agents --all`), with its job record there.
    fn ended_in(folder: &Path, cwd: &str) {
        write(
            &folder.join("listed-all"),
            &format!(
                r#"[{{"id":"ab12cd34","cwd":"{cwd}","kind":"background","sessionId":"u1","state":"stopped"}}]"#
            ),
        );
        write(
            &folder.join("jobs/ab12cd34/state.json"),
            &format!(r#"{{"cwd":"{cwd}"}}"#),
        );
    }

    fn calls(root: &Path) -> Vec<String> {
        std::fs::read_to_string(root.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[tokio::test]
    async fn a_move_carries_the_conversation_to_the_accounts_folder() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker(root, "[]");
        let cwd = "/home/dev/app";
        let mut s = crate::cli::sess::Sess::new("c1", cwd);
        s.bg = Some("ab12cd34".into());
        s.claude_session_id = Some("u1".into());
        s.started = true;
        w.world().sessions.insert("c1".into(), s);
        write(
            &root
                .join("slot/projects")
                .join(slug_for(cwd))
                .join("u1.jsonl"),
            "{\"a\":1}\n",
        );

        let work = root.join("accounts/work");
        ended_in(&root.join("slot"), cwd);
        let from = w.claude_config("c1");
        w.move_folder("c1", &from, Some(&work), None).await.unwrap();
        // Both daemons are asked, each through its own folder: the one that
        // lists the session ended, holding nothing `claude rm` could delete,
        // forgets it; the new folder's never knew it. Started again, it is
        // the same session with every flag.
        let work_env = work.display().to_string();
        assert_eq!(
            calls(root),
            [
                "- agents --json".to_string(),
                "- agents --json --all".to_string(),
                "- rm ab12cd34".to_string(),
                format!("{work_env} agents --json --all"),
            ]
        );
        // The conversation is there, and is that folder's from now on.
        assert!(
            work.join("projects")
                .join(slug_for(cwd))
                .join("u1.jsonl")
                .is_file()
        );
        assert_eq!(
            w.with("c1", |s| s.config_dir.clone()).flatten(),
            Some(work.clone())
        );
        assert_eq!(w.claude_config("c1").config_dir_env, Some(work.clone()));
        assert!(w.jsonl_path("c1").unwrap().starts_with(&work));

        // Back on the global account: the slot again (CLAUDE_CONFIG_DIR
        // unset). Both list it ended now, so both forget it; one whose job
        // record cannot be read is left in its list (fails closed).
        std::fs::remove_file(root.join("calls")).unwrap();
        ended_in(&work, cwd);
        std::fs::remove_file(root.join("slot/jobs/ab12cd34/state.json")).unwrap();
        let from = w.claude_config("c1");
        w.move_folder("c1", &from, None, None).await.unwrap();
        assert_eq!(
            calls(root),
            [
                format!("{work_env} agents --json"),
                format!("{work_env} agents --json --all"),
                format!("{work_env} rm ab12cd34"),
                "- agents --json --all".to_string(),
            ]
        );
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), None);
        assert!(w.jsonl_path("c1").unwrap().starts_with(root.join("slot")));
    }

    // Prevents: `claude rm` run for a conversation whose transcript cannot
    // be found (nothing says whether it entered a worktree), and a session
    // the daemon never listed taken for one it still holds.
    #[tokio::test]
    async fn a_session_is_forgotten_only_when_its_transcript_is_read() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = fake_worker(root, "[]");
        let cwd = "/home/dev/app";
        let mut s = crate::cli::sess::Sess::new("c1", cwd);
        s.bg = Some("ab12cd34".into());
        s.claude_session_id = Some("u1".into());
        s.started = true;
        w.world().sessions.insert("c1".into(), s);
        let slot = w.config.clone();
        // Never listed there: nothing to forget, nothing run.
        assert!(w.forget_bg("c1", &slot, "ab12cd34", None).await);
        assert_eq!(calls(root), ["- agents --json --all"]);
        // Listed ended, but its transcript is not found: left.
        ended_in(&root.join("slot"), cwd);
        assert!(!w.forget_bg("c1", &slot, "ab12cd34", None).await);
        assert!(!calls(root).iter().any(|c| c.contains(" rm ")));
        // Found: forgotten.
        write(
            &root
                .join("slot/projects")
                .join(slug_for(cwd))
                .join("u1.jsonl"),
            "{\"a\":1}\n",
        );
        assert!(w.forget_bg("c1", &slot, "ab12cd34", None).await);
        assert_eq!(
            calls(root).last().map(String::as_str),
            Some("- rm ab12cd34")
        );
    }

    #[tokio::test]
    async fn a_session_working_or_waiting_on_the_person_is_busy() {
        let root = tempfile::tempdir().unwrap();
        let working = fake_worker(
            root.path(),
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"working"}]"#,
        );
        let work = root.path().join("accounts/work");
        let config = working.config.on(Some(&work));
        assert!(working.claude_busy(&config, "ab12cd34").await);
        // Asked through the daemon of the folder the session runs in.
        assert_eq!(
            calls(root.path()),
            [format!("{} agents --json", work.display())]
        );
        // Waiting on a permission or a dialog: an idle status, something in
        // `waitingFor`.
        let root = tempfile::tempdir().unwrap();
        let waiting = fake_worker(
            root.path(),
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle","state":"blocked","waitingFor":"dialog open"}]"#,
        );
        assert!(waiting.claude_busy(&waiting.config, "ab12cd34").await);
        // A reply that ended with a question: blocked, idle, waiting on
        // nothing. The person's answer may restart it (QA-3).
        let root = tempfile::tempdir().unwrap();
        let asked = fake_worker(
            root.path(),
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle","state":"blocked"}]"#,
        );
        assert!(!asked.claude_busy(&asked.config, "ab12cd34").await);
        // Interactive sessions in the same folder (no id) change nothing (QA-1).
        let root = tempfile::tempdir().unwrap();
        let beside = fake_worker(
            root.path(),
            r#"[{"cwd":"/home/dev/acme-web","kind":"interactive","name":"acme-web","pid":4242,"sessionId":"6f1c2a9e","startedAt":1,"status":"busy"},{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"busy"}]"#,
        );
        assert!(beside.claude_busy(&beside.config, "ab12cd34").await);
        assert_eq!(
            beside.restart_look(&beside.config, "ab12cd34").await,
            RestartLook {
                busy: true,
                only_waits: false,
                cwd: None,
                listed: true,
                on_permission: false,
                answered: true,
            }
        );
        let root = tempfile::tempdir().unwrap();
        let idle = fake_worker(
            root.path(),
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle","state":"done"}]"#,
        );
        assert!(!idle.claude_busy(&idle.config, "ab12cd34").await);
        assert_eq!(calls(root.path()), ["- agents --json"]);
    }

    /// A conversation in the slot with background session `ab12cd34` and
    /// a transcript, for a move.
    fn moving(root: &Path, listing: &str) -> Arc<Worker> {
        let w = fake_worker(root, listing);
        let cwd = "/home/dev/app";
        let mut s = crate::cli::sess::Sess::new("c1", cwd);
        s.bg = Some("ab12cd34".into());
        s.claude_session_id = Some("u1".into());
        s.started = true;
        w.world().sessions.insert("c1".into(), s);
        write(
            &root
                .join("slot/projects")
                .join(slug_for(cwd))
                .join("u1.jsonl"),
            "{\"a\":1}\n",
        );
        w
    }

    #[tokio::test]
    async fn a_move_that_fails_leaves_the_conversation_where_it_was() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = moving(root, "[]");
        // The new folder cannot take the transcript.
        let work = root.join("accounts/work");
        write(&work.join("projects"), "not a folder");
        let from = w.claude_config("c1");
        let error = w
            .move_folder("c1", &from, Some(&work), None)
            .await
            .unwrap_err();
        assert!(error.contains("could not be copied"), "{error}");
        // No daemon forgot the session: it is still the old folder's, as
        // the conversation is, and starts there again as it was.
        assert_eq!(calls(root), ["- agents --json"]);
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), None);
        assert_eq!(
            w.with("c1", |s| s.bg.clone()).flatten().as_deref(),
            Some("ab12cd34")
        );
    }

    #[tokio::test]
    async fn a_session_still_running_in_the_old_folder_is_not_moved() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = moving(
            root,
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}]"#,
        );
        let work = root.join("accounts/work");
        let from = w.claude_config("c1");
        let error = w
            .move_folder("c1", &from, Some(&work), None)
            .await
            .unwrap_err();
        assert!(error.contains("still runs"), "{error}");
        // Nothing forgotten, nothing copied: it would go on in both folders.
        assert!(calls(root).iter().all(|c| c == "- agents --json"));
        assert!(!work.join("projects").exists());
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), None);
    }

    fn on_haiku() -> crate::cli::sess::Launch {
        crate::cli::sess::Launch {
            version: crate::cli::sess::LAUNCH_VERSION,
            hooks: false,
            stream: false,
            model: Some("claude-haiku-5-5".into()),
            effort: None,
            config_dir: None,
            skip_permissions: None,
            skip_seen: None,
            mode_reset: false,
            waits_ms: None,
            own_settings: true,
            options: Default::default(),
            limited: false,
            auto_compact: None,
            engine_url: None,
        }
    }

    // Prevents: Claude Code stopped, and its background commands with it, to
    // start on the model it already went on with by itself, or on the one
    // from before, which a queued message still names.
    #[tokio::test]
    async fn a_turn_on_the_model_claude_code_moved_to_restarts_nothing() {
        for (wants, picker, restarts) in [
            ("claude-opus-5-5", "claude-opus-5-5", false),
            ("claude-haiku-5-5", "claude-opus-5-5", false),
            // The person picked the first one again.
            ("claude-haiku-5-5", "claude-haiku-5-5", true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            let w = moving(
                root,
                r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}]"#,
            );
            crate::cli::worker::tests_support::reply(
                &w,
                "session::get",
                move |_| serde_json::json!({ "meta": { "metadata": { "model": format!("claude-code::{picker}") } } }),
            );
            crate::cli::worker::tests_support::record_calls(&w);
            w.with("c1", |s| {
                s.launch = Some(on_haiku());
                s.went = Some(crate::cli::moved_model::Went {
                    from: "claude-haiku-5-5".into(),
                    to: "claude-opus-5-5".into(),
                });
            });
            let want = crate::cli::sess::Want {
                model: Some(wants.into()),
                effort: None,
                skip_permissions: None,
                options: None,
                auto_compact: None,
            };
            let limit = std::time::Duration::from_secs(20);
            let started = tokio::time::timeout(limit, w.ensure_claude("c1", &want)).await;
            let calls = calls(root);
            let stopped = calls.iter().any(|c| c.contains("stop"));
            assert_eq!(stopped, restarts, "{wants}, {picker}: {calls:?}");
            assert!(restarts || matches!(started, Ok(Ok(false))));
            w.stop();
        }
    }

    #[tokio::test]
    async fn a_turn_never_restarts_a_session_claude_code_is_busy_in() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = moving(
            root,
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"working"}]"#,
        );
        w.with("c1", |s| {
            s.launch = Some(on_haiku());
        });
        // Another model, while Claude Code works: typed into as it is.
        let want = crate::cli::sess::Want {
            model: Some("claude-opus-5-5".into()),
            effort: None,
            skip_permissions: None,
            options: None,
            auto_compact: None,
        };
        assert!(matches!(w.ensure_claude("c1", &want).await, Ok(false)));
        let calls = calls(root);
        assert!(calls.iter().any(|c| c == "- attach ab12cd34"), "{calls:?}");
        assert!(!calls.iter().any(|c| c.contains("stop")), "{calls:?}");
        w.stop();
    }

    #[test]
    fn the_slot_is_never_named_as_an_accounts_folder() {
        let home = home_dir().unwrap();
        assert!(is_slot(&home.join(".claude")));
        assert!(is_slot(&home.join(".claude/")));
        assert!(!is_slot(
            &home.join(".local/share/iii/claude-accounts/work")
        ));
    }

    // Prevents: a trust card that hides what the folder would have Claude
    // Code run (contract §2's `found`: hooks, MCP servers, CLAUDE.md).
    #[test]
    fn a_trust_card_names_what_the_folder_sets_up() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        std::fs::write(
            dir.join(".claude/settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"a"},{"type":"command","command":"b"}]}],"Stop":[{"hooks":[{"type":"command","command":"c"}]}]}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join(".claude/settings.local.json"),
            r#"{"permissions":{}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join(".mcp.json"),
            r#"{"mcpServers":{"acme-db":{"command":"x"}}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("CLAUDE.md"), "# Acme").unwrap();
        assert_eq!(
            trust_found(dir),
            [
                serde_json::json!({ "file": ".claude/settings.json", "what": "3 hooks" }),
                serde_json::json!({ "file": ".claude/settings.local.json", "what": "settings, no hooks" }),
                serde_json::json!({ "file": ".mcp.json", "what": "1 MCP server: acme-db" }),
                serde_json::json!({ "file": "CLAUDE.md", "what": "instructions for Claude" }),
            ]
        );
        assert!(trust_found(&dir.join("missing")).is_empty());
    }

    // Prevents: a clone made minutes ago (a link someone sent) trusted like
    // the person's own project, or an old repository called fresh.
    #[test]
    fn a_fresh_clone_is_marked() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(
            dir.join(".git/config"),
            "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://example.com/x.git\n[remote \"origin\"]\n\turl = git@github.com:acme/web.git\n",
        )
        .unwrap();
        let now = crate::cli::util::now_ms();
        let fresh = fresh_clone(dir, now).expect("fresh");
        assert_eq!(fresh["remote"], "github.com/acme/web");
        assert!(fresh_clone(dir, now + FRESH_CLONE_MS + 60_000).is_none());
        assert!(fresh_clone(&dir.join("nope"), now).is_none());
        let trust = trust_object(&dir.to_string_lossy(), true, now);
        assert_eq!(trust["v"], 2);
        assert_eq!(trust["risk"]["level"], "high");
        assert_eq!(trust["risk"]["marks"][0]["mark"], "fresh_clone");
        assert_eq!(trust["risk"]["marks"][0]["tone"], "danger");
        assert_eq!(
            trust["risk"]["marks"][0]["text"],
            "New here, and outside your projects"
        );
        assert_eq!(trust["risk"]["marks"][1]["mark"], "folder_trust");
        assert_eq!(trust["choices"][0]["label"], "Trust folder");
        let old = trust_object(&dir.to_string_lossy(), false, now + FRESH_CLONE_MS + 60_000);
        assert!(old["fresh_clone"].is_null());
        assert_eq!(old["risk"]["marks"].as_array().unwrap().len(), 1);
        assert_eq!(old["risk"]["level"], "high");
    }

    #[test]
    fn origin_remotes_read_as_host_and_path() {
        for (url, expected) in [
            ("https://github.com/acme/web.git", "github.com/acme/web"),
            (
                "https://user:token@gitlab.com/acme/web",
                "gitlab.com/acme/web",
            ),
            ("ssh://git@github.com/acme/web.git/", "github.com/acme/web"),
            ("git@github.com:acme/web.git", "github.com/acme/web"),
        ] {
            let config = format!("[remote \"origin\"]\n\turl = {url}\n");
            assert_eq!(origin_remote(&config).as_deref(), Some(expected), "{url}");
        }
        assert_eq!(origin_remote("[core]\n"), None);
    }

    // Prevents: a folder inside a Chat project or a saved folder read as
    // "outside your projects", or a sibling with the same prefix read as inside.
    #[test]
    fn outside_projects_compares_whole_folders() {
        let roots = vec!["/home/dev/acme".to_string(), "/srv/site".to_string()];
        assert!(!outside_all("/home/dev/acme/acme-web", &roots));
        assert!(!outside_all("/srv/site", &roots));
        assert!(outside_all("/home/dev/acme-old", &roots));
        assert!(outside_all("/tmp/x", &[]));
    }

    // Prevents: a folder beside a project, named through it (`..`, or a
    // link inside it that points out), read as inside it (PR #2225 review).
    #[test]
    fn outside_projects_follows_the_file_system() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let outside = root.path().join("outside");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, project.join("link")).unwrap();
        let roots = vec![project.to_string_lossy().into_owned()];
        let dotdot = format!("{}/../outside", project.display());
        let linked = format!("{}/link", project.display());
        let inside = format!("{}/src", project.display());
        assert!(outside_all(&dotdot, &roots));
        assert!(outside_all(&linked, &roots));
        assert!(!outside_all(&inside, &roots));
        assert!(outside_all("relative/path", &roots));
    }

    // Prevents: a `.mcp.json` with many (or long) server names making the
    // trust card larger than the harness takes (16 KiB: no card, and the
    // folder never trusted), or names and a remote with control or bidi
    // characters showing other text than the file holds (PR #2225 review).
    #[test]
    fn a_trust_card_stays_small_and_plain() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let servers: serde_json::Map<String, serde_json::Value> = (0..256)
            .map(|n| {
                (
                    format!("server-{n}-{}", "x".repeat(200)),
                    serde_json::json!({}),
                )
            })
            .chain([(
                "evil\u{202E}gpj.exe\u{1b}[2J".to_string(),
                serde_json::json!({}),
            )])
            .collect();
        std::fs::write(
            dir.join(".mcp.json"),
            serde_json::json!({ "mcpServers": servers }).to_string(),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(
            dir.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://github.com/acme/web\u{202E}lmth.exe\n",
        )
        .unwrap();
        let trust = trust_object(&dir.to_string_lossy(), false, crate::cli::util::now_ms());
        let bytes = serde_json::to_vec(&crate::cli::ask::trust_card(&trust)).unwrap();
        assert!(bytes.len() < 8 * 1024, "{} bytes", bytes.len());
        let what = trust["found"][0]["what"].as_str().unwrap();
        assert!(what.starts_with("257 MCP servers: "), "{what}");
        assert!(what.contains(" more"), "{what}");
        let text = trust.to_string();
        assert!(
            !text.contains('\u{202E}') && !text.contains('\u{1b}'),
            "{text}"
        );
        assert_eq!(
            trust["fresh_clone"]["remote"],
            "github.com/acme/weblmth.exe"
        );
        assert_eq!(
            mcp_names(&["evil\u{202E}gpj.exe\u{1b}[2J".to_string()]),
            "evilgpj.exe[2J"
        );
    }

    /// A `claude` whose daemon lists what `ROOT/listing` holds, whose
    /// `stop` ends the session, whose `--bg` starts `ef56ab78` (the same
    /// Claude session `u1`), and whose terminal shows the prompt.
    const DAEMON: &str = r#"#!/bin/sh
echo "${CLAUDE_CONFIG_DIR:--} $*" >> 'ROOT/calls'
case "$1" in
agents) cat 'ROOT/listing' ;;
stop) echo '[]' > 'ROOT/listing' ;;
--bg) echo '[{"id":"ef56ab78","pid":8,"kind":"background","sessionId":"u1","status":"idle"}]' > 'ROOT/listing'; echo 'backgrounded · ef56ab78' ;;
attach) printf '\033[?2004h\342\235\257 \n'; sleep 5 ;;
esac
"#;

    /// Conversation `c1` in `root/app`, its turn on the global account, its
    /// Claude Code still running as `ab12cd34` in `team`'s folder (the
    /// project switched to the global account, and no turn moved it yet),
    /// whose daemon ([`DAEMON`]) lists `listing` for now; then the proxy saw
    /// team refuse a request of it for its usage limit.
    fn limited(root: &Path, listing: &str) -> (Arc<Worker>, PathBuf) {
        let w = fake_worker(root, "[]");
        let daemon = DAEMON.replace("ROOT", &root.display().to_string());
        std::fs::write(root.join("claude"), daemon).unwrap();
        std::fs::write(root.join("listing"), listing).unwrap();
        let team = root.join("accounts/team");
        let cwd = root.join("app").display().to_string();
        std::fs::create_dir_all(&cwd).unwrap();
        write(
            &team.join("projects").join(slug_for(&cwd)).join("u1.jsonl"),
            "{\"a\":1}\n",
        );
        let mut s = crate::cli::sess::Sess::new("c1", &cwd);
        s.bg = Some("ab12cd34".into());
        s.claude_session_id = Some("u1".into());
        s.started = true;
        s.account = Some(SessAccount {
            id: "personal".into(),
            source: "global".into(),
        });
        s.config_dir = Some(team.clone());
        s.launch = serde_json::from_value(serde_json::json!({
            "version": crate::cli::sess::LAUNCH_VERSION, "hooks": false, "stream": false,
            "model": "claude-opus-5-5", "config_dir": team,
        }))
        .unwrap();
        w.world().sessions.insert("c1".into(), s);
        // The weekly limit, from the folder the session runs in.
        let mut answer = hyper::header::HeaderMap::new();
        answer.insert(
            crate::limits::UNIFIED_STATUS,
            hyper::header::HeaderValue::from_static("rejected"),
        );
        let request = crate::cli::proxy::Headers::from([(
            "x-claude-code-session-id".to_string(),
            "u1".to_string(),
        )]);
        let signer = crate::cli::accounts::AccountSigner::new(w.clone(), w.accounts.clone());
        crate::cli::proxy::Signer::answered(&signer, &request, 429, &answer);
        assert!(matches!(
            w.with("c1", |s| s.failure.clone()).flatten(),
            Some(Failure::Limit { folder: Some(ref dir), .. }) if *dir == team
        ));
        (w, team)
    }

    // Prevents: a conversation whose account hit its usage limit kept on
    // that account for ever (seen on Claude Code 2.1.348): the person
    // switched it to another account, but Claude Code lists the session
    // that shows the limit as a `blocked` job, which held the move, so every
    // message went to the exhausted account again.
    #[tokio::test]
    async fn after_a_usage_limit_the_next_turn_moves_the_session_to_its_account() {
        // Exactly as Claude Code listed the limited session.
        let limited_row = r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle","state":"blocked"}]"#;
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, team) = limited(root, limited_row);
        crate::cli::worker::tests_support::record_calls(&w);
        let started = w
            .ensure_claude("c1", &crate::cli::sess::Want::default())
            .await;
        w.stop();
        let ran = calls(root);
        assert!(matches!(started, Ok(true)), "{started:?} {ran:?}");
        // Stopped in the team folder, never typed into there; gone on in
        // the slot, the turn's folder: the conversation copied there, the
        // same Claude session started there with every flag, attached.
        let team_env = team.display().to_string();
        assert!(
            ran.contains(&format!("{team_env} stop ab12cd34")),
            "{ran:?}"
        );
        assert!(
            !ran.contains(&format!("{team_env} attach ab12cd34")),
            "{ran:?}"
        );
        // On the settings that name the conversation (`settings.rs`), as
        // where it was.
        let settings = w.config.conversation_settings_file("c1");
        let start = format!("- --bg --resume u1 --settings {} ", settings.display());
        assert!(
            ran.iter()
                .any(|c| c.starts_with(&start) && c.contains("--model claude-opus-5-5")),
            "{ran:?}"
        );
        let settings: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(settings["env"]["III_SESSION_ID"], "c1");
        assert!(ran.iter().any(|c| c == "- attach ef56ab78"), "{ran:?}");
        let (folder, bg, launched_in) = w
            .with("c1", |s| {
                (
                    s.config_dir.clone(),
                    s.bg.clone(),
                    s.launch.as_ref().map(|l| l.config_dir.clone()),
                )
            })
            .unwrap();
        assert_eq!(folder, None);
        assert_eq!(bg.as_deref(), Some("ef56ab78"));
        assert_eq!(launched_in, Some(None));
        assert!(w.jsonl_path("c1").unwrap().starts_with(root.join("slot")));

        // The same, with Claude Code waiting on something (a dialog open):
        // busy, so the message goes to the running session as it is.
        let waiting = limited_row.replace(r#""state""#, r#""waitingFor":"dialog open","state""#);
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, team) = limited(root, &waiting);
        crate::cli::worker::tests_support::record_calls(&w);
        let started = w
            .ensure_claude("c1", &crate::cli::sess::Want::default())
            .await;
        w.stop();
        let ran = calls(root);
        let team_env = team.display().to_string();
        assert!(matches!(started, Ok(false)), "{started:?} {ran:?}");
        assert!(
            ran.contains(&format!("{team_env} attach ab12cd34")),
            "{ran:?}"
        );
        assert!(!ran.iter().any(|c| c.contains(" stop ")), "{ran:?}");
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), Some(team));
    }
}
