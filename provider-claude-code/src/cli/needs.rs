//! What Claude Code asked with no card of its own, one line each in the
//! worker's folder (`terminal-needs.jsonl`): the dialog as drawn, the Claude
//! Code version, whether the Chat could answer it, and how it ended. Each one
//! the Chat could not answer is a case for the worker to learn, so that
//! nobody has to open Claude Code's terminal.
//! `claude-code::terminal::needs` lists them.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::js::clip;
use crate::cli::labels::sanitize;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

/// The most a record keeps of a dialog, in characters.
const TEXT_MAX: usize = 4_000;
/// Past this size the file keeps its newest records, up to half of it.
const FILE_MAX: usize = 1024 * 1024;
/// How many `claude-code::terminal::needs` answers unless asked otherwise.
const LIST_DEFAULT: usize = 50;

/// One time Claude Code waited on the person outside its hooks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Need {
    /// The card's question id, or one of the record's own.
    pub id: String,
    pub at_ms: u64,
    /// The conversation's iii session.
    pub session_id: String,
    pub claude_version: Option<String>,
    /// permission_prompt | dialog (one with no card of its own),
    /// answer_not_taken (a permission answered in the Chat that Claude Code
    /// did not take), message_not_typed (a dialog kept the Chat's message out).
    pub kind: String,
    /// Where the person could answer: chat (a card with the dialog's
    /// options) | terminal (only there).
    pub answer_in: String,
    /// What Claude Code showed.
    pub text: String,
    /// The dialog's options, when the card offered them.
    #[serde(default)]
    pub options: Vec<String>,
    /// chosen_in_chat | answered_in_terminal (the person said so on the
    /// card) | closed_in_terminal (the dialog went with no choice from the
    /// Chat: as a rule, answered there) | stopped | asked_again (a message
    /// came beside the card, which opened again below it) | turned_down (the
    /// card answered with none of the options: the terminal's card follows) |
    /// failed (the card did not open, or the terminal did not take the
    /// option chosen in the Chat); none while it waits, or when the worker
    /// did not see its end.
    pub outcome: Option<String>,
    /// The option chosen in the Chat.
    pub choice: Option<String>,
    pub ended_at_ms: Option<u64>,
}

/// One writer at a time: a trim rewrites the file.
static FILE: Mutex<()> = Mutex::new(());

/// The records of `file`, oldest first, each as last written. A line no
/// worker could have written whole (a crash) is skipped.
fn read(file: &Path) -> Vec<Need> {
    let mut needs: Vec<Need> = Vec::new();
    for need in std::fs::read(file)
        .unwrap_or_default()
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Need>(line).ok())
    {
        match needs.iter_mut().find(|n| n.id == need.id) {
            Some(known) => *known = need,
            None => needs.push(need),
        }
    }
    needs
}

/// Whether `file` ends where a line does (an empty or missing one does).
fn ends_a_line(file: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let last = || -> std::io::Result<u8> {
        let mut file = std::fs::File::open(file)?;
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        Ok(last[0])
    };
    last().map_or(true, |b| b == b'\n')
}

fn append(file: &Path, need: &Need) -> Result<()> {
    let mut line = serde_json::to_string(need)? + "\n";
    // A line cut short (a crash as it was written) does not take this one.
    if !ends_a_line(file) {
        line.insert(0, '\n');
    }
    let size = std::fs::metadata(file).map_or(0, |m| m.len());
    if size + line.len() as u64 > FILE_MAX as u64 {
        let mut size = 0;
        let mut lines: Vec<String> = read(file)
            .iter()
            .rev()
            .filter_map(|n| serde_json::to_string(n).ok())
            .map(|line| line + "\n")
            .take_while(|line| {
                size += line.len();
                size <= FILE_MAX / 2
            })
            .collect();
        lines.reverse();
        let beside = file.with_extension("jsonl.new");
        crate::cli::hooks::write_private(&beside, lines.concat().as_bytes())?;
        std::fs::rename(&beside, file)?;
    }
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(file)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .with_context(|| format!("writing {}", file.display()))
}

impl Worker {
    fn needs_file(&self) -> PathBuf {
        self.config.state_dir.join("terminal-needs.jsonl")
    }

    /// The Claude Code that runs: the version its binary's link names
    /// (`~/.local/share/claude/versions/2.1.356`).
    pub(crate) fn claude_version(&self) -> Option<String> {
        let binary = std::fs::canonicalize(&self.config.claude_bin).ok()?;
        let name = binary.file_name()?.to_str()?;
        name.starts_with(|c: char| c.is_ascii_digit())
            .then(|| name.to_string())
    }

    /// [`Self::claude_version`], or what Claude Code said when asked
    /// ([`Self::read_version`]).
    pub(crate) fn version_known(&self) -> Option<String> {
        let said = || {
            let said = self.version_said.lock();
            said.unwrap_or_else(PoisonError::into_inner).clone()
        };
        self.claude_version().or_else(said)
    }

    /// Asks a Claude Code whose binary doesn't name its version (installed
    /// by npm) for it.
    pub(crate) async fn read_version(&self) {
        if self.claude_version().is_some() {
            return;
        }
        let said = crate::cli::bg::version(&self.config).await;
        if let Err(error) = &said {
            tracing::warn!(
                error = format!("{error:#}"),
                "Claude Code did not say its version"
            );
        }
        *self
            .version_said
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = said.ok();
    }

    /// Records that Claude Code waits on the person about `text`. With
    /// `options`, a card offers them; with none, only the terminal answers.
    pub fn need_opened(&self, id: &str, need: &str, kind: &str, text: &str, options: Vec<String>) {
        let answer_in = if options.is_empty() {
            "terminal"
        } else {
            "chat"
        };
        let need = Need {
            id: need.to_string(),
            at_ms: now_ms(),
            session_id: id.to_string(),
            claude_version: self.claude_version(),
            kind: kind.to_string(),
            answer_in: answer_in.to_string(),
            text: sanitize(text, true).chars().take(TEXT_MAX).collect(),
            options,
            outcome: None,
            choice: None,
            ended_at_ms: None,
        };
        if answer_in == "terminal" {
            tracing::warn!(
                session = %id, need = %need.id, kind, claude = need.claude_version.as_deref().unwrap_or("?"),
                shows = %clip(need.text.lines().next().unwrap_or_default(), 120),
                "only Claude Code's terminal can answer this; recorded in terminal-needs.jsonl"
            );
        }
        let _one = FILE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = append(&self.needs_file(), &need) {
            tracing::warn!(%error, "what Claude Code waits on could not be recorded");
        }
    }

    /// Records how the need `need` ended; the first end stays.
    pub fn need_ended(&self, need: &str, outcome: &str, choice: Option<&str>) {
        let _one = FILE.lock().unwrap_or_else(PoisonError::into_inner);
        let file = self.needs_file();
        let Some(mut known) = read(&file)
            .into_iter()
            .find(|n| n.id == need && n.outcome.is_none())
        else {
            return;
        };
        known.outcome = Some(outcome.to_string());
        known.choice = choice.map(str::to_string);
        known.ended_at_ms = Some(now_ms());
        if let Err(error) = append(&file, &known) {
            tracing::warn!(%error, "how what Claude Code waited on ended could not be recorded");
        }
    }

    /// `claude-code::terminal::needs`: the records, newest first.
    pub fn needs_list(&self, request: &crate::cli::surface::NeedsRequest) -> Value {
        let file = self.needs_file();
        let needs: Vec<Need> = {
            let _one = FILE.lock().unwrap_or_else(PoisonError::into_inner);
            read(&file)
        }
        .into_iter()
        .rev()
        .filter(|n| {
            request
                .session_id
                .as_ref()
                .is_none_or(|id| *id == n.session_id)
        })
        .filter(|n| request.answer_in.as_ref().is_none_or(|w| *w == n.answer_in))
        .collect();
        let total = needs.len();
        let limit = request.limit.map_or(LIST_DEFAULT, |n| n as usize);
        json!({
            "needs": needs.into_iter().take(limit).collect::<Vec<_>>(),
            "total": total,
            "file": file.to_string_lossy(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::surface::NeedsRequest;
    use crate::cli::worker::tests_support::worker;

    // Prevents: a case that sent the person to the terminal leaving no trace
    // (devserver, 2026-12-23), a record that says how it ended listed twice,
    // and its dialog readable by other users of the machine.
    #[test]
    fn a_need_is_recorded_once_with_its_end() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        std::fs::create_dir_all(&w.config.state_dir).unwrap();
        w.need_opened("c1", "n1", "dialog", "Pick\u{7} a file\n1. One", vec![]);
        w.need_opened("c2", "n2", "dialog", "Resume?", vec!["Yes".into()]);
        w.need_ended("n2", "chosen_in_chat", Some("Yes"));
        w.need_ended("n2", "closed_in_terminal", None);
        w.need_ended("unknown", "stopped", None);

        let all = w.needs_list(&NeedsRequest::default());
        assert_eq!(all["total"], 2);
        assert_eq!(all["needs"][0]["id"], "n2");
        assert_eq!(all["needs"][0]["outcome"], "chosen_in_chat");
        assert_eq!(all["needs"][0]["choice"], "Yes");
        assert_eq!(all["needs"][1]["text"], "Pick a file\n1. One");
        assert_eq!(all["needs"][1]["outcome"], Value::Null);
        let only = w.needs_list(&NeedsRequest {
            answer_in: Some("terminal".into()),
            ..Default::default()
        });
        assert_eq!(only["total"], 1);
        assert_eq!(only["needs"][0]["id"], "n1");
        let mode = std::fs::metadata(w.needs_file()).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }

    // Prevents: a record that grows with no end, or a trim that drops the
    // newest cases.
    #[test]
    fn a_long_record_keeps_its_newest() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        std::fs::create_dir_all(&w.config.state_dir).unwrap();
        let text = "x".repeat(TEXT_MAX);
        for n in 0..300 {
            w.need_opened("c1", &format!("n{n}"), "dialog", &text, vec![]);
        }
        let size = std::fs::metadata(w.needs_file()).unwrap().len();
        assert!(size <= FILE_MAX as u64, "{size}");
        assert!(size > (FILE_MAX / 4) as u64, "{size}");
        assert_eq!(
            w.needs_list(&NeedsRequest::default())["needs"][0]["id"],
            "n299"
        );
    }

    // Prevents: a write cut short by a crash emptying the list, or taking
    // the next record with it (PR #2556 review).
    #[test]
    fn a_line_cut_short_costs_only_itself() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        std::fs::create_dir_all(&w.config.state_dir).unwrap();
        w.need_opened("c1", "n1", "dialog", "Resume?", vec![]);
        let mut torn = std::fs::read(w.needs_file()).unwrap();
        torn.extend_from_slice(b"{\"id\":\"n2\",\"text\":\"\xe2\x9d");
        std::fs::write(w.needs_file(), torn).unwrap();
        w.need_opened("c1", "n3", "dialog", "Trust?", vec![]);
        w.need_ended("n3", "stopped", None);
        let all = w.needs_list(&NeedsRequest::default());
        assert_eq!(all["total"], 2, "{all}");
        assert_eq!(all["needs"][0]["id"], "n3");
        assert_eq!(all["needs"][0]["outcome"], "stopped");
    }

    // Prevents: the line break put after a line cut short taking the file
    // over its size (PR #2556 review).
    #[test]
    fn a_line_cut_short_counts_in_the_size() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        std::fs::create_dir_all(&w.config.state_dir).unwrap();
        w.need_opened("c1", "n1", "dialog", "Resume?", vec![]);
        let record = std::fs::metadata(w.needs_file()).unwrap().len() as usize;
        std::fs::write(w.needs_file(), "x".repeat(FILE_MAX - record)).unwrap();
        w.need_opened("c1", "n2", "dialog", "Resume?", vec![]);
        let size = std::fs::metadata(w.needs_file()).unwrap().len();
        assert!(size <= FILE_MAX as u64, "{size}");
        assert_eq!(w.needs_list(&NeedsRequest::default())["total"], 1);
    }
}
