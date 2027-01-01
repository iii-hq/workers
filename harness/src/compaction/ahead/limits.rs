//! When the summary written ahead is started, and when it is due.

use crate::autocompact;
use crate::clients::session::LoadedEntry;
use crate::context_snapshot::ContextSnapshotV1;
use crate::ids;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;

/// How full the context is, of the size it compacts at, when the summary is
/// started.
const START_PERCENT: u64 = 85;
/// Kept free below the model's own limit: context-manager's gate also counts
/// what this module's sum does not see (hook reserves, provider framing).
const LIMIT_MARGIN_PERCENT: u64 = 5;
/// What one tool result counts at most: context-manager caps it there.
pub(super) const RESULT_CAP_TOKENS: u64 = 20_000;
const IMAGE_TOKENS: u64 = 1_600;

/// Where a turn's conversation compacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    /// The size it compacts at: the setting, or the model's own limit.
    pub(super) due: u64,
    /// The next request may not go out above this without compacting first.
    pub(super) hard: u64,
}

pub(super) fn limits(setting: Option<u64>, usable: u64) -> Limits {
    let fits = usable - usable * LIMIT_MARGIN_PERCENT / 100;
    match autocompact::effective_tokens(setting, usable) {
        Some(due) => Limits {
            due: due.min(fits),
            hard: autocompact::cap_tokens(due).min(fits),
        },
        None => Limits {
            due: fits,
            hard: fits,
        },
    }
}

pub(super) fn starts_at(due: u64) -> u64 {
    due * START_PERCENT / 100
}

/// What the messages after the snapshot's own reply add to the next request:
/// two characters a token, since dense text bills far more than the usual
/// four and an early swap costs nothing.
pub(super) fn added_since(entries: &[LoadedEntry], last: &ContextSnapshotV1) -> u64 {
    let reply = ids::assistant_entry_id(&last.turn_id, last.step);
    let Some(at) = entries.iter().rposition(|entry| entry.entry_id == reply) else {
        return 0;
    };
    entries[at + 1..]
        .iter()
        .filter_map(|entry| entry.message.as_ref())
        .map(|message| match message {
            AgentMessage::User(user) => tokens_of(&user.content),
            AgentMessage::Assistant(reply) => tokens_of(&reply.content),
            AgentMessage::FunctionResult(result) => {
                tokens_of(&result.content).min(RESULT_CAP_TOKENS)
            }
            AgentMessage::Custom(_) => 0,
        })
        .sum()
}

fn tokens_of(blocks: &[ContentBlock]) -> u64 {
    blocks
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } | ContentBlock::Thinking { text, .. } => {
                text.len() as u64 / 2
            }
            ContentBlock::RedactedThinking { data } => data.len() as u64 / 2,
            ContentBlock::Image { .. } => IMAGE_TOKENS,
            ContentBlock::File { .. } => 0,
            ContentBlock::FunctionCall { arguments, .. } => arguments.to_string().len() as u64 / 2,
            ContentBlock::FunctionResult { content, .. } => {
                tokens_of(content).min(RESULT_CAP_TOKENS)
            }
        })
        .sum()
}
