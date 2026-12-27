//! `<bank>/journal.jsonl`: who changed a memory and why, one line per change,
//! kept [`KEEP_DAYS`] days. The records themselves say what was learnt and
//! what was dropped, and when; what they do not say is the author and the
//! reason, which only travelled in the `memory::on-item-changed` event.
//!
//! A line holds ids, never a memory's text: what a deleted memory said stays
//! where it always was, in the bank's own log.
//!
//! Best effort: a line that fails to write costs a name beside a change, so
//! it is logged and never fails the write it is about.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::events::ItemEvent;
use crate::types::Memory;

pub const FILE: &str = "journal.jsonl";

/// How long a change keeps its author and its reason.
pub const KEEP_DAYS: u64 = 90;

const DAY_MS: u64 = 86_400_000;

/// Who made a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum By {
    /// A person, outside any turn: a memory page, the CLI, a REST call.
    You,
    /// A conversation: what extraction read in it, or an agent's own call.
    Agent,
    /// The tidying that runs by itself: consolidation, and the sweep of
    /// work items that ended.
    Nightly,
}

/// What a change did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A memory that was not there.
    Learnt,
    /// The same words again: it counts as said once more.
    Said,
    /// Its text, labels or pin edited in place.
    Changed,
    /// Another memory took its place.
    Replaced,
    /// Forgotten: told to nobody.
    Forgotten,
    /// Forgotten or replaced before, and told again.
    Back,
    /// It left this bank for another one.
    Moved,
    /// A change taken back, as if it had not been made.
    Undone,
}

/// Who made a change and why, as the write that made it says it.
#[derive(Debug, Clone, Copy)]
pub struct Cause<'a> {
    pub by: By,
    pub reason: Option<&'a str>,
    /// What it did, when the event alone does not say it.
    pub kind: Option<Kind>,
}

impl<'a> Cause<'a> {
    pub fn by(by: By) -> Self {
        Self {
            by,
            reason: None,
            kind: None,
        }
    }

    pub fn why(self, reason: Option<&'a str>) -> Self {
        Self { reason, ..self }
    }

    pub fn kind(self, kind: Kind) -> Self {
        Self {
            kind: Some(kind),
            ..self
        }
    }
}

/// One change of one memory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub at: u64,
    pub id: String,
    /// The revision the change wrote.
    pub revision: u64,
    pub kind: Kind,
    pub by: By,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Line {
    pub(crate) fn of(event: ItemEvent, memory: &Memory, cause: Cause<'_>) -> Self {
        let kind = cause.kind.unwrap_or(match event {
            ItemEvent::Created if memory.revision == 0 => Kind::Learnt,
            ItemEvent::Created => Kind::Back,
            ItemEvent::Updated => Kind::Changed,
            ItemEvent::Superseded => Kind::Replaced,
            ItemEvent::Deleted => Kind::Forgotten,
        });
        Self {
            // A record's time never repeats, so it can be a moment ahead.
            at: crate::types::now_ms().max(memory.updated_at),
            id: memory.id.clone(),
            revision: memory.revision,
            kind,
            by: cause.by,
            reason: cause.reason.map(str::to_string),
        }
    }
}

/// Serializes every append with the rewrite that drops old lines: an append
/// landing on the file a rename replaces would be lost.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Appends `line` to the journal in `dir`, dropping what is past its days
/// once a week of it has gathered.
pub(crate) fn append(dir: &Path, line: &Line, now: u64) -> std::io::Result<()> {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = dir.join(FILE);
    let oldest = now.saturating_sub(KEEP_DAYS * DAY_MS);
    if first(&path).is_some_and(|line| line.at < oldest.saturating_sub(7 * DAY_MS)) {
        let mut kept = Vec::new();
        for line in lines(&path).into_iter().filter(|line| line.at >= oldest) {
            push(&mut kept, &line)?;
        }
        crate::store::write_atomic(&path, &kept)?;
    }
    let mut buf = Vec::new();
    push(&mut buf, line)?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?
        .write_all(&buf)
}

fn push(buf: &mut Vec<u8>, line: &Line) -> std::io::Result<()> {
    serde_json::to_writer(&mut *buf, line)?;
    buf.push(b'\n');
    Ok(())
}

fn first(path: &Path) -> Option<Line> {
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(path).ok()?)
        .read_line(&mut line)
        .ok()?;
    serde_json::from_str(&line).ok()
}

/// Every readable line; one torn by a crash is skipped.
fn lines(path: &Path) -> Vec<Line> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect()
}

/// The journal of a bank from `since` on, oldest first.
pub(crate) fn read(dir: &Path, since: u64) -> Vec<Line> {
    let mut lines = lines(&dir.join(FILE));
    lines.retain(|line| line.at >= since);
    lines
}

/// The line that wrote each revision, by memory id and revision.
pub(crate) fn by_revision(lines: &[Line]) -> HashMap<(&str, u64), &Line> {
    lines
        .iter()
        .map(|line| ((line.id.as_str(), line.revision), line))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, at: u64) -> Line {
        Line {
            at,
            id: id.into(),
            revision: 1,
            kind: Kind::Forgotten,
            by: By::You,
            reason: None,
        }
    }

    #[test]
    fn a_line_is_read_back_and_a_torn_one_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let now = 200 * DAY_MS;
        append(dir.path(), &line("a", now - 5), now).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.path().join(FILE))
            .unwrap()
            .write_all(b"{\"at\":12,\n")
            .unwrap();
        append(dir.path(), &line("b", now), now).unwrap();
        let ids: Vec<String> = read(dir.path(), 0).into_iter().map(|l| l.id).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(read(dir.path(), now).len(), 1);
        assert_eq!(read(&dir.path().join("nowhere"), 0), Vec::new());
    }

    #[test]
    fn lines_past_their_days_leave_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let start = 1_000 * DAY_MS;
        for day in 0..=KEEP_DAYS + 8 {
            let at = start + day * DAY_MS;
            append(dir.path(), &line(&day.to_string(), at), at).unwrap();
        }
        let left = lines(&dir.path().join(FILE));
        assert_eq!(left.first().unwrap().id, "8", "the oldest kept");
        assert_eq!(left.len() as u64, KEEP_DAYS + 1);
        assert!(!dir.path().join(format!(".{FILE}.tmp")).exists());
    }
}
