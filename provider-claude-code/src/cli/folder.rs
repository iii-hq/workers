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
//!   `~/.claude` as tmux's panes run on it, with the variable unset.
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

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::accounts::{AccountError, AccountHome};
use crate::cli::accounts::{Failure, SessAccount};
use crate::cli::bg;
use crate::cli::config::{Config, home_dir};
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
fn shell_word(text: &str) -> String {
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
    match env_dir {
        Some(dir) => format!(
            "env CLAUDE_CONFIG_DIR={} claude attach {bg}",
            shell_word(&dir.to_string_lossy())
        ),
        None => format!("claude attach {bg}"),
    }
}

/// Whether `dir` is the slot, `~/.claude`: never named in
/// `CLAUDE_CONFIG_DIR` (Claude Code would keep `.claude.json` inside it).
fn is_slot(dir: &Path) -> bool {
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
    /// the turn fails with that account's failure (recorded on the session),
    /// as a request the proxy could not sign would.
    pub async fn account_folder(&self, id: &str) -> Result<Option<PathBuf>, String> {
        let Some(account) = self
            .with(id, |s| s.account.clone())
            .flatten()
            .filter(SessAccount::pinned)
        else {
            return Ok(None);
        };
        match self.accounts.home(&account.id).await {
            Ok(AccountHome::Global) => Ok(None),
            Ok(AccountHome::Folder(dir)) => Ok((!is_slot(&dir)).then_some(dir)),
            Err(error) => {
                let message = error.message();
                tracing::warn!(session = %id, account = %account.id, %message, "the conversation's Claude Code account has no folder to run in");
                let failure = Failure::Account {
                    account: account.id.clone(),
                    unknown: matches!(error, AccountError::UnknownAccount(_)),
                    message: message.clone(),
                };
                self.with(id, |s| {
                    if s.failure.as_ref().is_none_or(|old| old.yields_to(&failure)) {
                        s.failure = Some(failure);
                    }
                });
                Err(message)
            }
        }
    }

    /// Whether Claude Code is busy in the background session `bg` (in the
    /// folder of `config`): working on a turn of its own, or waiting on the
    /// person (a question, a permission: the job's `blocked` state, with an
    /// `idle` status). A listing that fails says it is: a restart waits
    /// rather than stop a session that may be busy.
    pub async fn claude_busy(&self, config: &Config, bg: &str) -> bool {
        match bg::find(config, bg).await {
            Ok(row) => row.is_some_and(|r| {
                r.status.as_deref() == Some("working") || r.state.as_deref() == Some("blocked")
            }),
            Err(error) => {
                tracing::debug!(%error, "listing the background sessions failed");
                true
            }
        }
    }

    /// Waits until the daemon of `config`'s folder no longer runs the
    /// background session `bg` (just stopped, or found ended); an error when
    /// it still does, or cannot say: started in another folder too, the
    /// conversation would go on twice.
    async fn ended_in(&self, config: &Config, bg: &str) -> Result<(), String> {
        let mut last = String::new();
        for attempt in 0..ENDED_CHECKS {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(ENDED_PAUSE_MS)).await;
            }
            match bg::find(config, bg).await {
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
    ) -> Result<(), String> {
        let Some((bg_id, claude, cwd)) = self.with(id, |s| {
            (s.bg.clone(), s.claude_session_id.clone(), s.cwd.clone())
        }) else {
            return Err("conversation gone".into());
        };
        let target = self.config.on(to);
        if let Some(bg_id) = &bg_id {
            self.ended_in(from, bg_id).await?;
        }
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
            for (folder, config) in [("old", from), ("new", &target)] {
                if let Err(error) = bg::rm(config, bg_id).await {
                    // Never known there is the usual answer.
                    if format!("{error:#}").contains("No session matching") {
                        tracing::debug!(%error, bg = %bg_id, folder, "forgetting the background session there");
                    } else {
                        tracing::warn!(%error, bg = %bg_id, folder, "forgetting the background session there failed");
                    }
                }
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

/// How often, and how far apart, a move asks whether the session it
/// stopped has ended.
const ENDED_CHECKS: u32 = if cfg!(test) { 2 } else { 10 };
const ENDED_PAUSE_MS: u64 = if cfg!(test) { 10 } else { 300 };

#[cfg(test)]
mod tests {
    use super::*;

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
                "#!/bin/sh\necho \"${{CLAUDE_CONFIG_DIR:--}} $*\" >> '{}'\ncase \"$1\" in agents) echo '{listing}' ;; attach) printf '\\342\\235\\257 \\n'; sleep 5 ;; esac\n",
                root.join("calls").display()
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
        };
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let engine = crate::accounts::testing::FakeEngine::new(|id, _| panic!("unexpected {id}"));
        Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(crate::accounts::TmuxAccounts::new(engine)),
        )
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
        let from = w.claude_config("c1");
        w.move_folder("c1", &from, Some(&work)).await.unwrap();
        // Both daemons forget the session, each through its own folder:
        // started again, it is the same session with every flag.
        let work_env = work.display().to_string();
        assert_eq!(
            calls(root),
            [
                "- agents --json".to_string(),
                "- rm ab12cd34".to_string(),
                format!("{work_env} rm ab12cd34")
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

        // Back on the global account: the slot again (CLAUDE_CONFIG_DIR unset).
        std::fs::remove_file(root.join("calls")).unwrap();
        let from = w.claude_config("c1");
        w.move_folder("c1", &from, None).await.unwrap();
        assert_eq!(
            calls(root),
            [
                format!("{work_env} agents --json"),
                format!("{work_env} rm ab12cd34"),
                "- rm ab12cd34".to_string()
            ]
        );
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), None);
        assert!(w.jsonl_path("c1").unwrap().starts_with(root.join("slot")));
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
        // Waiting on a question or a permission: an idle status, a blocked job.
        let root = tempfile::tempdir().unwrap();
        let blocked = fake_worker(
            root.path(),
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle","state":"blocked"}]"#,
        );
        assert!(blocked.claude_busy(&blocked.config, "ab12cd34").await);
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
        let error = w.move_folder("c1", &from, Some(&work)).await.unwrap_err();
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
        let error = w.move_folder("c1", &from, Some(&work)).await.unwrap_err();
        assert!(error.contains("still runs"), "{error}");
        // Nothing forgotten, nothing copied: it would go on in both folders.
        assert!(calls(root).iter().all(|c| c == "- agents --json"));
        assert!(!work.join("projects").exists());
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), None);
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
            s.launch = Some(crate::cli::sess::Launch {
                version: crate::cli::sess::LAUNCH_VERSION,
                hooks: false,
                stream: false,
                model: Some("claude-haiku-5-5".into()),
                effort: None,
                config_dir: None,
            })
        });
        // Another model, while Claude Code works: typed into as it is.
        let want = crate::cli::sess::Want {
            model: Some("claude-opus-5-5".into()),
            effort: None,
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
}
