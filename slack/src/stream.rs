//! Stream assistant output back into Slack using native streaming
//! (`chat.startStream`/`appendStream`/`stopStream`), with a `chat.update`
//! fallback for workspaces without AI-app streaming. Each transcript entry of a
//! turn is a Slack message of its own: a stream can only grow, so the prose after
//! a function call cannot go on in the one before it.
//!
//! All state transitions for a session are serialized by a per-session lock
//! (`RuntimeState::stream_lock`) and gated by `message-updated` revision, so
//! concurrent revision events cannot lose appended text or open two streams
//! (mirrors telegram-bot's per-entry lock + revision monotonicity).

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::clients::slack;
use crate::deps::{Deps, SentEntry, StreamState};
use crate::httpio::now_unix;
use crate::kv;
use crate::types::AgentMessage;

/// How old a message may be to count as current when no running turn is known,
/// such as after this worker restarted in the middle of one.
const RECENT_MS: i64 = 60_000;

/// Whether a message written at `written_at` is of the present: of the running
/// turn, or recent when none is known. A store reload replays every entry of
/// every session, and a late rewrite can touch a reply of an earlier turn:
/// neither belongs in the thread again.
fn is_current(deps: &Deps, session_id: &str, written_at: i64) -> bool {
    let since = match deps.runtime.turns.get(session_id) {
        Some(turn) => turn.started_at,
        None => now_unix() * 1000 - RECENT_MS,
    };
    written_at >= since
}

/// Handle a revision of the assistant message stored as a session's
/// `entry_id`. `revision` is the entry's `message-updated` revision (0 for the
/// initial `message-added`).
pub async fn on_assistant_message(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    message: &AgentMessage,
    revision: u64,
) -> Result<(), Error> {
    let text = message.text();
    let text = text.as_str();
    if text.trim().is_empty() {
        return Ok(());
    }
    let seen = deps
        .runtime
        .streams
        .get(session_id)
        .is_some_and(|st| st.entry_id == entry_id || st.earlier.contains_key(entry_id));
    if !seen && !is_current(deps, session_id, message.timestamp) {
        return Ok(());
    }

    let lock = deps.runtime.stream_lock(session_id);
    let _guard = lock.lock().await;

    // Seed stream state from the session's target on first sight.
    if !deps.runtime.streams.contains_key(session_id) {
        let Some(target) = kv::session_target(deps, session_id).await else {
            return Ok(());
        };
        let is_dm = channel_is_dm(&target.channel);
        deps.runtime.streams.insert(
            session_id.to_string(),
            StreamState {
                channel: target.channel,
                thread_ts: target.thread_ts,
                recipient_user_id: if is_dm {
                    None
                } else {
                    target.recipient_user_id
                },
                recipient_team_id: if is_dm { None } else { target.team },
                is_dm,
                entry_id: entry_id.to_string(),
                ..StreamState::default()
            },
        );
    }

    let mut st = deps
        .runtime
        .streams
        .get(session_id)
        .map(|r| r.clone())
        .unwrap();

    if st.entry_id != entry_id {
        // Events of two entries written within a few milliseconds can swap, so
        // an earlier one can still bring words. It goes on where it stopped.
        let next = match st.earlier.remove(entry_id) {
            Some(sent) if revision <= sent.revision || !grows(&sent, text) => return Ok(()),
            sent => sent.unwrap_or_default(),
        };
        close(deps, &st).await;
        let sent = SentEntry {
            // A closed stream takes no more; an edited message does.
            ts: st.ts.take().filter(|ts| ts.starts_with("update:")),
            start: st.start,
            text: std::mem::replace(&mut st.last_text, next.text),
            revision: std::mem::replace(&mut st.last_revision, next.revision),
        };
        // Without a message of its own to go on in, the rest opens one.
        st.start = match next.ts {
            Some(_) => next.start,
            None => st.last_text.len(),
        };
        st.ts = next.ts;
        let left = std::mem::replace(&mut st.entry_id, entry_id.to_string());
        st.earlier.insert(left, sent);
        // Kept also when the new message cannot be started below.
        deps.runtime
            .streams
            .insert(session_id.to_string(), st.clone());
    }

    // Drop stale/out-of-order revisions once streaming has started.
    if should_skip_revision(st.ts.is_some(), revision, st.last_revision) {
        return Ok(());
    }

    // A stream can only add text; a rewrite can't be retracted, so skip it
    // rather than duplicate content. An edited message takes one.
    if !is_edited(&st) && !text.starts_with(&st.last_text) {
        tracing::warn!(
            session_id,
            "assistant text rewritten mid-stream; skipping append"
        );
    } else {
        deliver(deps, session_id, &mut st, text).await?;
    }
    st.last_revision = st.last_revision.max(revision);
    keep(deps, session_id, &st);
    Ok(())
}

/// Whether the current message is one that is edited, not a stream.
fn is_edited(st: &StreamState) -> bool {
    st.ts.as_deref().is_some_and(|ts| ts.starts_with("update:"))
}

fn keep(deps: &Deps, session_id: &str, st: &StreamState) {
    deps.runtime
        .streams
        .insert(session_id.to_string(), st.clone());
}

/// Bring Slack up to `text`, in as many messages as it takes. The state is kept
/// after every step that reached Slack, so a refused one goes on from there with
/// the next revision.
async fn deliver(
    deps: &Deps,
    session_id: &str,
    st: &mut StreamState,
    text: &str,
) -> Result<(), Error> {
    loop {
        if st.ts.is_none() {
            match start_stream(deps, st).await {
                Ok(ts) => st.ts = Some(ts),
                Err(e) => {
                    // Fallback: create a normal message and edit it as text grows.
                    tracing::warn!(error = %e, "startStream failed; using chat.update fallback");
                    let end = message_end(text, st.start, st.start);
                    let ts = post_message(deps, st, &part(text, st.start, st.start, end)).await?;
                    st.ts = Some(format!("update:{ts}"));
                    st.last_text = text[..end].to_string();
                }
            }
            keep(deps, session_id, st);
        }

        let ts = st.ts.clone().unwrap_or_default();
        let end = if let Some(real_ts) = ts.strip_prefix("update:") {
            let end = message_end(text, st.start, st.start);
            if st.last_text != text[..end] {
                update_message(deps, st, real_ts, &part(text, st.start, st.start, end)).await?;
            }
            end
        } else {
            let sent = st.last_text.len();
            let end = message_end(text, st.start, sent);
            let more = part(text, st.start, sent, end);
            if !more.is_empty() {
                append_stream(deps, st, &ts, &more).await?;
            }
            end
        };
        st.last_text = text[..end].to_string();
        keep(deps, session_id, st);
        if end == text.len() {
            return Ok(());
        }
        close(deps, st).await;
        st.ts = None;
        st.start = end;
        keep(deps, session_id, st);
    }
}

/// Slack refuses a message, or a stream as a whole, above 12,000 characters
/// (`msg_too_long`). Past the first number a message ends at the next line, and
/// at the second it ends anyway; the rest is room for a code fence and for what
/// Slack escapes.
const MESSAGE_CHARS: (usize, usize) = (10_000, 11_000);

/// Where the message that begins at `start` ends in `text`: at the end, or where
/// the reply goes on in another message. Never before `sent`, which Slack has.
fn message_end(text: &str, start: usize, sent: usize) -> usize {
    let at = |chars: usize| {
        text[start..]
            .char_indices()
            .nth(chars)
            .map_or(text.len(), |(i, _)| start + i)
    };
    let from = at(MESSAGE_CHARS.0).max(sent);
    let limit = at(MESSAGE_CHARS.1).max(from);
    let room = &text[from..limit];
    match room.find('\n') {
        Some(line) => from + line + 1,
        None if limit == text.len() => limit,
        None => room.rfind(' ').map_or(limit, |space| from + space + 1),
    }
}

/// `text[from..end]` as Slack gets it, in the message that begins at `start`: a
/// code block cut in two is closed in one message and opened again in the next.
fn part(text: &str, start: usize, from: usize, end: usize) -> String {
    let mut out = String::new();
    if from == start && in_code(&text[..start]) {
        out.push_str("```\n");
    }
    out.push_str(&text[from..end]);
    if end < text.len() && in_code(&text[..end]) {
        if !text[..end].ends_with('\n') {
            out.push('\n');
        }
        out.push_str("```");
    }
    out
}

/// Whether `text` ends inside a code block.
fn in_code(text: &str) -> bool {
    text.lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count()
        % 2
        == 1
}

/// Whether `text` says more of an earlier entry than what reached Slack.
fn grows(sent: &SentEntry, text: &str) -> bool {
    match delta(&sent.text, text) {
        Delta::Append(suffix) => !suffix.is_empty(),
        // Only an edited message can take a rewrite.
        Delta::Reset => sent.ts.is_some(),
    }
}

/// Close the current entry's stream; an edited message is persistent already.
async fn close(deps: &Deps, st: &StreamState) {
    if let Some(ts) = &st.ts
        && !ts.starts_with("update:")
    {
        let _ = slack::call(
            deps,
            "chat.stopStream",
            json!({ "channel": st.channel, "ts": ts }),
        )
        .await;
    }
}

/// Drop a session's stream state, its step and its lock, under that lock, without
/// calling Slack: what the end of the turn removes, for when there is no bot to
/// finalize with, or its thread shows nothing more.
pub async fn forget(deps: &Deps, session_id: &str) {
    let lock = deps.runtime.stream_lock(session_id);
    let _guard = lock.lock().await;
    deps.runtime.streams.remove(session_id);
    deps.runtime.steps.remove(session_id);
    // Revisions that took or wait on this lock keep it; it goes when none do.
    deps.runtime.release_stream_lock(session_id, &lock);
}

/// Finalize the stream at turn end.
pub async fn finalize(deps: &Deps, session_id: &str) -> Result<(), Error> {
    let lock = deps.runtime.stream_lock(session_id);
    let _guard = lock.lock().await;

    let removed = deps.runtime.streams.remove(session_id);
    let Some((_, st)) = removed else {
        deps.runtime.release_stream_lock(session_id, &lock);
        return Ok(());
    };
    close(deps, &st).await;
    // Best-effort clear of the assistant-thread status (no-op outside assistant threads).
    let _ = slack::call(
        deps,
        "assistant.threads.setStatus",
        json!({ "channel_id": st.channel, "thread_ts": st.thread_ts, "status": "" }),
    )
    .await;
    deps.runtime.release_stream_lock(session_id, &lock);
    Ok(())
}

async fn start_stream(deps: &Deps, st: &StreamState) -> Result<String, Error> {
    let mut params = json!({ "channel": st.channel, "thread_ts": st.thread_ts });
    // Streaming into a channel (not a DM) requires both recipient fields.
    if !st.is_dm {
        if let Some(uid) = &st.recipient_user_id {
            params["recipient_user_id"] = json!(uid);
        }
        if let Some(team) = &st.recipient_team_id {
            params["recipient_team_id"] = json!(team);
        }
    }
    let resp = slack::call(deps, "chat.startStream", params).await?;
    resp.get("ts")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::Handler("chat.startStream: missing ts".into()))
}

async fn append_stream(deps: &Deps, st: &StreamState, ts: &str, delta: &str) -> Result<(), Error> {
    slack::call(
        deps,
        "chat.appendStream",
        json!({
            "channel": st.channel,
            "ts": ts,
            "chunks": [{ "type": "markdown_text", "text": delta }],
        }),
    )
    .await?;
    Ok(())
}

async fn post_message(deps: &Deps, st: &StreamState, text: &str) -> Result<String, Error> {
    let resp = slack::call(
        deps,
        "chat.postMessage",
        json!({ "channel": st.channel, "thread_ts": st.thread_ts, "markdown_text": text }),
    )
    .await?;
    resp.get("ts")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::Handler("chat.postMessage: missing ts".into()))
}

async fn update_message(deps: &Deps, st: &StreamState, ts: &str, text: &str) -> Result<(), Error> {
    slack::call(
        deps,
        "chat.update",
        json!({ "channel": st.channel, "ts": ts, "markdown_text": text }),
    )
    .await?;
    Ok(())
}

/// How `cur` relates to the already-sent `prev`.
enum Delta {
    /// `cur` extends `prev`; carries the new suffix.
    Append(String),
    /// `cur` is not an extension of `prev` (a rewrite).
    Reset,
}

fn delta(prev: &str, cur: &str) -> Delta {
    match cur.strip_prefix(prev) {
        Some(suffix) => Delta::Append(suffix.to_string()),
        None => Delta::Reset,
    }
}

/// True for a Slack DM channel id (`D…`); DMs take no streaming recipients.
fn channel_is_dm(channel: &str) -> bool {
    channel.starts_with('D')
}

/// Whether a streamed revision should be skipped as stale/out-of-order. Once a
/// stream message exists, only strictly-newer revisions apply; revision 0 (the
/// initial `message-added`) is never skipped.
fn should_skip_revision(stream_started: bool, revision: u64, last_revision: u64) -> bool {
    stream_started && revision != 0 && revision <= last_revision
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_returns_suffix() {
        assert!(matches!(delta("hel", "hello"), Delta::Append(s) if s == "lo"));
        assert!(matches!(delta("", "hi"), Delta::Append(s) if s == "hi"));
        assert!(matches!(delta("abc", "abc"), Delta::Append(s) if s.is_empty()));
    }

    #[test]
    fn delta_handles_reset() {
        assert!(matches!(delta("abc", "xyz"), Delta::Reset));
        // A shorter rewrite (truncation) is also a reset, not a prefix.
        assert!(matches!(delta("abcdef", "abc"), Delta::Reset));
    }

    #[test]
    fn channel_is_dm_detects_dm_ids() {
        assert!(channel_is_dm("D012ABC"));
        assert!(!channel_is_dm("C012ABC")); // public channel
        assert!(!channel_is_dm("G012ABC")); // private channel / mpim
        assert!(!channel_is_dm(""));
    }

    #[test]
    fn revision_guard_skips_stale_once_started() {
        // Before the stream message exists, nothing is skipped.
        assert!(!should_skip_revision(false, 5, 9));
        // Initial message-added (revision 0) is never skipped.
        assert!(!should_skip_revision(true, 0, 7));
        // Newer revision applies.
        assert!(!should_skip_revision(true, 8, 7));
        // Equal or older revision is stale -> skipped.
        assert!(should_skip_revision(true, 7, 7));
        assert!(should_skip_revision(true, 3, 7));
    }
}
