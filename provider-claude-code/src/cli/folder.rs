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
//! id in a daemon that never knew it. A session Claude Code reports working
//! is never moved: the change waits for the next turn.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::accounts::{AccountError, AccountHome};
use crate::cli::accounts::{Failure, SessAccount};
use crate::cli::bg;
use crate::cli::config::{Config, home_dir};
use crate::cli::worker::{Worker, slug_for};

/// What a turn's start does about the folder of a background session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderStep {
    /// It runs where the turn's account is.
    Stay,
    /// It moves to the account's folder before the turn types.
    Move,
    /// Claude Code is working: it stays for this turn and moves at the next.
    Wait,
}

/// The step for a session in `current` whose turn's account is in `wanted`;
/// `working`: Claude Code says the session is in a turn of its own.
pub fn folder_step(current: Option<&Path>, wanted: Option<&Path>, working: bool) -> FolderStep {
    if current == wanted {
        FolderStep::Stay
    } else if working {
        FolderStep::Wait
    } else {
        FolderStep::Move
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

/// Whether `from` may replace `to`: `to` is missing, or `from` is longer (a
/// transcript only grows), or as long.
fn may_replace(from: &Path, to: &Path) -> std::io::Result<bool> {
    let source = std::fs::metadata(from)?;
    let Ok(target) = std::fs::symlink_metadata(to) else {
        return Ok(true);
    };
    Ok(target.is_file() && source.len() >= target.len())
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

/// Copies the files under `from` into `to`, keeping its layout; a file the
/// other folder has a longer copy of stays. Links are not followed.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() && may_replace(&entry.path(), &target)? {
            copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

/// What [`share_transcript`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Shared {
    /// Both folders see the same file (they share `projects`).
    Same,
    Copied,
    /// No transcript yet: there is no conversation to carry over.
    Nothing,
}

/// Makes the config folder `to_dir` see session `uuid`'s conversation, which
/// lives under `from_dir`: `<uuid>.jsonl` and its `<uuid>/` folder
/// (sub-agents, tool results) copied into the same project folder there,
/// unless it is already the same file. A longer copy there (the
/// conversation went on in that folder) is never overwritten: an error.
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
    if !may_replace(&source, &target).map_err(fail)? {
        return Err(format!(
            "{} has a longer copy of this conversation, which was not overwritten",
            to_dir.display()
        ));
    }
    std::fs::create_dir_all(&folder).map_err(fail)?;
    copy_file(&source, &target).map_err(fail)?;
    let sibling = source.with_extension("");
    if sibling.is_dir() {
        copy_tree(&sibling, &folder.join(uuid)).map_err(fail)?;
    }
    Ok(Shared::Copied)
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

    /// Whether Claude Code says the background session `bg` (in the folder
    /// of `config`) is in a turn of its own. A listing that fails says it
    /// is: a move waits rather than stop a session that may be working.
    pub async fn claude_works(&self, config: &Config, bg: &str) -> bool {
        match bg::find(config, bg).await {
            Ok(row) => row.is_some_and(|r| r.status.as_deref() == Some("working")),
            Err(error) => {
                tracing::debug!(%error, "listing the background sessions failed");
                true
            }
        }
    }

    /// Moves the conversation `id`, whose background session `from` ran in
    /// (stopped by now), to the folder `to`: the old folder's daemon forgets
    /// the session (started there again later, it would start a copy under
    /// another id), and so does the new one's if it knew it from an earlier
    /// stay; the transcript is copied there unless both share it; and the
    /// conversation is the new folder's from then on, so the launch that
    /// follows starts it there.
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
            for (folder, config) in [("old", from), ("new", &target)] {
                if let Err(error) = bg::rm(config, bg_id).await {
                    tracing::debug!(%error, bg = %bg_id, folder, "forgetting the background session there");
                }
            }
        }
        if let Some(uuid) = claude.clone() {
            let (from_dir, to_dir) = (from.config_dir.clone(), target.config_dir.clone());
            let shared = tokio::task::spawn_blocking(move || {
                share_transcript(&from_dir, &to_dir, &cwd, &uuid)
            })
            .await
            .map_err(|error| format!("copying the conversation failed ({error})"))??;
            tracing::info!(session = %id, ?shared, "the conversation's transcript in its new folder");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_moves_between_turns_only() {
        let work = Path::new("/accounts/work");
        let other = Path::new("/accounts/other");
        assert_eq!(folder_step(None, None, false), FolderStep::Stay);
        assert_eq!(folder_step(Some(work), Some(work), true), FolderStep::Stay);
        // Pinned to another account, or back on the global one: idle, it
        // moves now; working, at the next turn.
        assert_eq!(folder_step(None, Some(work), false), FolderStep::Move);
        assert_eq!(folder_step(Some(work), None, false), FolderStep::Move);
        assert_eq!(
            folder_step(Some(work), Some(other), false),
            FolderStep::Move
        );
        assert_eq!(folder_step(None, Some(work), true), FolderStep::Wait);
        assert_eq!(folder_step(Some(work), None, true), FolderStep::Wait);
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
            Ok(Shared::Copied)
        );
        let copied = work.join("projects").join(slug_for(cwd));
        assert_eq!(
            std::fs::read_to_string(copied.join("s1.jsonl")).unwrap(),
            "{\"a\":1}\n{\"b\":2}\n"
        );
        assert!(copied.join("s1/subagents/agent-x.jsonl").is_file());
        assert!(copied.join("s1/tool-results/t.txt").is_file());

        // The conversation went on there: copied back, the longer one wins.
        write(
            &copied.join("s1.jsonl"),
            "{\"a\":1}\n{\"b\":2}\n{\"d\":4}\n",
        );
        assert_eq!(
            share_transcript(&work, &slot, cwd, "s1"),
            Ok(Shared::Copied)
        );
        assert!(
            std::fs::read_to_string(project.join("s1.jsonl"))
                .unwrap()
                .ends_with("{\"d\":4}\n")
        );
        // A longer copy where it goes is never overwritten.
        write(
            &project.join("s1.jsonl"),
            "{\"a\":1}\n{\"b\":2}\n{\"d\":4}\n{\"e\":5}\n",
        );
        write(&copied.join("s1.jsonl"), "{\"a\":1}\n");
        let error = share_transcript(&work, &slot, cwd, "s1").unwrap_err();
        assert!(error.contains("longer copy"), "{error}");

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

    /// A worker whose `claude` is a fake that logs each call with the
    /// `CLAUDE_CONFIG_DIR` it got (`-` for none) to `<root>/calls`, and
    /// lists `listing` for `agents`.
    fn fake_worker(root: &Path, listing: &str) -> Arc<Worker> {
        use std::os::unix::fs::PermissionsExt;
        let bin = root.join("claude");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"${{CLAUDE_CONFIG_DIR:--}} $*\" >> '{}'\ncase \"$1\" in agents) echo '{listing}' ;; esac\n",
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
                format!("{work_env} rm ab12cd34"),
                "- rm ab12cd34".to_string()
            ]
        );
        assert_eq!(w.with("c1", |s| s.config_dir.clone()).flatten(), None);
        assert!(w.jsonl_path("c1").unwrap().starts_with(root.join("slot")));
    }

    #[tokio::test]
    async fn only_a_session_claude_code_calls_working_waits() {
        let root = tempfile::tempdir().unwrap();
        let working = fake_worker(
            root.path(),
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"working"}]"#,
        );
        let work = root.path().join("accounts/work");
        let config = working.config.on(Some(&work));
        assert!(working.claude_works(&config, "ab12cd34").await);
        // Asked through the daemon of the folder the session runs in.
        assert_eq!(
            calls(root.path()),
            [format!("{} agents --json", work.display())]
        );
        let root = tempfile::tempdir().unwrap();
        let idle = fake_worker(
            root.path(),
            r#"[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}]"#,
        );
        assert!(!idle.claude_works(&idle.config, "ab12cd34").await);
        assert_eq!(calls(root.path()), ["- agents --json"]);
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
