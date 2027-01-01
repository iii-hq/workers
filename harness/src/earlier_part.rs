//! What iii's own agent reads of the part of a chat that another agent had.
//!
//! The transcript holds that agent's calls and results, and iii's model must
//! not take them for its own. So the first turn after such a part writes the
//! part down once as text, framed as data ([`crate::handoff`]), in a
//! [`MODEL_NOTICE`] of its own kind, and the window opens at that text
//! ([`crate::turn_loop::compaction_anchor`]). iii's own turns from before the
//! other agent are in the text as well: one border, and nothing before it is
//! read twice.
//!
//! The border is the line of the chat's move to iii. A chat that went back to
//! an earlier message, or a copy made at one, can end where another agent had
//! it: there the border is behind the last thing an agent wrote.
//!
//! What the old agent still writes before iii's first message is in the text as
//! well.
//!
//! The text is logged behind the message that began the turn, and the model
//! reads it before that message ([`Unread`]).

use serde_json::{Map, Value, json};

use crate::clients::SessionClient;
use crate::clients::session::{LoadedCustom, LoadedEntry};
use crate::context_path::COMPACTION;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::III;
use crate::handoff::{self, Handoff};
use crate::handover::{self, PAST_KEY};
use crate::types::message::AgentMessage;
use crate::window::MODEL_NOTICE;

/// The `kind` of the notice.
pub(crate) const KIND: &str = "earlier_conversation";
/// The text of a part in which nothing was said.
const NOTHING: &str =
    "Another agent had this conversation before you, and nothing was said in it yet.";

/// Whether `entry` is the text of an earlier part.
pub(crate) fn is_text(entry: &LoadedEntry) -> bool {
    let custom = entry.custom.as_ref();
    custom.is_some_and(|custom| custom.custom_type == MODEL_NOTICE && custom.data["kind"] == KIND)
}

fn is_summary(entry: &LoadedEntry) -> bool {
    let custom = entry.custom.as_ref();
    custom.is_some_and(|custom| custom.custom_type == COMPACTION)
}

/// Whether `entry` is something an agent wrote, or the line of a move: no
/// agent has read what comes after the last of these.
pub(crate) fn is_border(entry: &LoadedEntry) -> bool {
    matches!(
        entry.message,
        Some(AgentMessage::Assistant(_) | AgentMessage::FunctionResult(_))
    ) || handoff::move_of(entry).is_some()
}

/// What a walk along the path has met that a text would stand before: the
/// messages sent since an agent last wrote or the chat moved. Behind the line of
/// a move to iii they stay, whatever is written, as iii writes a text before it
/// answers.
#[derive(Default)]
pub(crate) struct Unread {
    sent: Vec<String>,
    came_to_iii: bool,
}

impl Unread {
    /// Go past `entry`; `shown`: the model reads it. The entries to put behind it
    /// when it is a text.
    pub(crate) fn pass(&mut self, entry: &LoadedEntry, shown: bool) -> Option<Vec<String>> {
        if is_text(entry) {
            self.came_to_iii = false;
            return Some(self.sent.clone());
        }
        if let Some(line) = handoff::move_of(entry) {
            self.came_to_iii = line["to"] == III;
            self.sent.clear();
        } else if is_border(entry) {
            if !self.came_to_iii {
                self.sent.clear();
            }
        } else if shown {
            self.sent.push(entry.entry_id.clone());
        }
        None
    }
}

/// Where the part that iii's model has not read yet ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// At the line of the move to iii, by its place on the path, or behind what
    /// the old agent still wrote before iii's first message.
    Line(usize),
    /// Behind the last [`is_border`] entry.
    LastBorder,
}

/// What the path itself says; `Err` when only the chat's metadata can tell,
/// as no move and no text is on it.
fn end_on(path: &[LoadedEntry]) -> Result<Option<End>, ()> {
    for (at, entry) in path.iter().enumerate().rev() {
        if is_text(entry) || is_summary(entry) {
            return Ok(None);
        }
        if let Some(line) = handoff::move_of(entry) {
            return Ok(Some(match line["to"] == III {
                true => End::Line(at),
                false => End::LastBorder,
            }));
        }
    }
    let replied = |entry: &LoadedEntry| matches!(entry.message, Some(AgentMessage::Assistant(_)));
    if path.iter().any(replied) {
        Err(())
    } else {
        Ok(None)
    }
}

/// Whether another agent had the chat first.
fn began_elsewhere(metadata: &Map<String, Value>) -> bool {
    let first = metadata.get(PAST_KEY).and_then(|past| past.get(0));
    first.is_some_and(|first| first["harness"].as_str().is_some_and(|first| first != III))
}

/// The entry the text stops before; empty when nothing comes after the part.
fn border(path: &[LoadedEntry], end: End) -> &str {
    let is_sent = |entry: &LoadedEntry| matches!(entry.message, Some(AgentMessage::User(_)));
    let entry = match end {
        End::Line(at) => {
            let behind = &path[at + 1..];
            let first = behind.iter().position(is_sent).unwrap_or(behind.len());
            match behind[..first].iter().any(is_border) {
                true => behind.get(first),
                false => path.get(at),
            }
        }
        End::LastBorder => path.get(path.iter().rposition(is_border).map_or(0, |at| at + 1)),
    };
    entry.map_or("", |entry| entry.entry_id.as_str())
}

/// The path iii reads, and who reads it.
pub(crate) struct Reader<'a> {
    pub session_id: &'a str,
    /// The entry the text is written as.
    pub entry_id: String,
    pub origin: Value,
    /// The path opens after the chat's first entry ([`crate::context_path`]).
    pub partial: bool,
    /// Nothing was read of the chat yet: a turn's first step, or a compaction.
    pub begins: bool,
}

/// The part of `path` that iii's model has not read, as text, and the entry it
/// stops before.
async fn owed(
    deps: &Deps,
    session: &SessionClient,
    path: &[LoadedEntry],
    reader: &Reader<'_>,
) -> Result<Option<(String, Option<Handoff>)>, HarnessError> {
    let end = match end_on(path) {
        Ok(end) => end,
        Err(()) if reader.begins => {
            let metadata = session.metadata_of(reader.session_id).await?;
            metadata
                .is_some_and(|metadata| began_elsewhere(&metadata))
                .then_some(End::LastBorder)
        }
        Err(()) => None,
    };
    let Some(end) = end else { return Ok(None) };
    let stop = border(path, end).to_string();
    // The text is made of the whole chat, whatever this step read of it.
    let whole;
    let path = if reader.partial {
        whole = session.messages(reader.session_id, true).await?;
        whole.as_slice()
    } else {
        path
    };
    let text = handoff::rendered(deps, reader.session_id, path, &stop).await;
    Ok(Some((stop, text)))
}

fn entry(text: String, reader: Reader<'_>) -> LoadedEntry {
    LoadedEntry {
        entry_id: reader.entry_id,
        message: None,
        custom: Some(LoadedCustom {
            custom_type: MODEL_NOTICE.into(),
            data: json!({ "kind": KIND, "text": text }),
        }),
        sender: None,
        origin: Some(reader.origin),
    }
}

/// Write the text a turn of iii's owes its model, and add it to `path`.
pub(crate) async fn write(
    deps: &Deps,
    session: &SessionClient,
    path: &mut Vec<LoadedEntry>,
    reader: Reader<'_>,
) -> Result<(), HarnessError> {
    let Some((stop, text)) = owed(deps, session, path, &reader).await? else {
        return Ok(());
    };
    let session_id = reader.session_id;
    // For the chat's line, before the entry: a try after it finds the entry.
    handover::iii_was_given(deps, session_id, &stop, text.as_ref()).await;
    // Written with nothing in it too: by the entry later turns know that what
    // follows is iii's own.
    let text = text.map_or_else(|| NOTHING.to_string(), |text| text.text);
    let entry = entry(text, reader);
    if let Some(custom) = &entry.custom {
        let data = custom.data.clone();
        let origin = entry.origin.as_ref();
        session
            .append_custom(session_id, MODEL_NOTICE, data, &entry.entry_id, origin)
            .await?;
    }
    path.push(entry);
    Ok(())
}

/// Add the text to `path` alone, for a compaction that comes before iii's first
/// turn: its record then stands for what it read.
pub(crate) async fn show(
    deps: &Deps,
    session: &SessionClient,
    path: &mut Vec<LoadedEntry>,
    reader: Reader<'_>,
) -> Result<(), HarnessError> {
    let Some((stop, Some(text))) = owed(deps, session, path, &reader).await? else {
        return Ok(());
    };
    // The turns after the compaction write no text, so this is what iii gets.
    handover::iii_was_given(deps, reader.session_id, &stop, Some(&text)).await;
    path.push(entry(text.text, reader));
    Ok(())
}

#[cfg(test)]
#[path = "earlier_part_tests.rs"]
mod tests;
