//! Messages addressed to the person (stage 4, D80 to D88): a channel's worker
//! reports them with `control-plane::messages::received`, and the control plane
//! decides everything else. A conversation is a thread, an activity of the
//! provider `messages`; while a message waits for an answer the thread has one
//! open item of kind `message`. The link to a project, the context, the agent's
//! brief and the three ways to answer live here and nowhere else.

pub mod actions;
pub mod brief;
pub mod link;
mod stored;
pub mod thread;

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use iii_activity::channel::{InboundMessage, MAX_INBOUND_TEXT, ReceivedResponse};
use iii_activity::{Actor, Authority, CallerCheck, Origin, now_ms};
use iii_sdk::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

use crate::ctx::Ctx;
use crate::functions::{db, register_async, remote};

pub use thread::Thread;

/// The internal provider of the threads, and the kind of their activities.
pub const PROVIDER: &str = "messages";
pub const KIND: &str = "message.thread";
/// The kind of the item a waiting message raises.
pub const ITEM_KIND: &str = "message";

/// Q12 (a): what the person's agent sends ends with a line that says so. The
/// text the person edits and sends has none.
pub const SIGN_AGENT_REPLIES: bool = true;
/// Q13 (a): a message no clue and no agent could tie to a project still raises
/// its item, but the summary and the bell do not count it; the Console lists it
/// in "Other messages".
pub const UNLINKED_NEEDS_YOU: bool = false;
/// A thread with no message for this long and no open item is over.
pub const QUIET_MS: i64 = 24 * 3_600_000;
/// The text of a thread stays this many days after it ended (D87).
pub const KEEP_DAYS: i64 = 30;

/// What the module keeps in memory: the provider's counters, one writer at a
/// time for `received`, and the briefs being made.
pub struct State {
    pub(crate) instance_id: String,
    pub(crate) started_at: i64,
    seq: AtomicU64,
    pub(crate) writer: tokio::sync::Mutex<()>,
    /// Threads whose brief is being made, and whether a newer message asked for another.
    pub(crate) briefing: Mutex<HashMap<String, bool>>,
    check: CallerCheck,
}

impl Default for State {
    fn default() -> Self {
        Self {
            instance_id: uuid::Uuid::new_v4().to_string(),
            started_at: now_ms(),
            seq: AtomicU64::new(0),
            writer: tokio::sync::Mutex::new(()),
            briefing: Mutex::new(HashMap::new()),
            check: CallerCheck::control_plane(),
        }
    }
}

impl State {
    pub(crate) fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::SeqCst) + 1
    }
}

/// The text of the line an agent's reply ends with (Q12). The recipient reads
/// it, so it names the person as their channel shows them: "your agent" would
/// read as the recipient's own.
pub fn agent_signature(person: Option<&str>) -> String {
    match person {
        Some(person) => format!("— sent by {person}'s agent"),
        None => "— sent by an agent".to_owned(),
    }
}

/// `text` without the line that signs an agent's reply.
pub fn unsigned(text: &str) -> &str {
    match text.rsplit_once("\n\n") {
        Some((said, line)) if line.starts_with("— sent by ") => said,
        _ => text,
    }
}

/// Cuts `text` to at most `max` bytes at a character boundary.
pub fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let end = (0..=max)
        .rev()
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0);
    &text[..end]
}

/// `text` in at most `max` characters, cut after its last whole word.
pub fn cut_words(text: &str, max: usize) -> &str {
    let text = text.trim();
    let Some((end, next)) = text.char_indices().nth(max) else {
        return text;
    };
    let kept = &text[..end];
    let whole = if next.is_whitespace() {
        kept
    } else {
        kept.rsplit_once(char::is_whitespace)
            .map_or(kept, |(whole, _)| whole)
    };
    whole.trim_end()
}

/// The first line of a text, short enough for an item's description.
pub fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

// --- received -----------------------------------------------------------------------------------

/// What `control-plane::messages::received` does with one message (4.2.1). Only
/// the worker that registers the channel's `deliver` may call it, and only a
/// channel whose manifest has `inbound`.
pub async fn received(ctx: &Arc<Ctx>, message: InboundMessage) -> Result<ReceivedResponse, Error> {
    let found = crate::channels::the_channel(ctx, &message.channel).await?;
    if found.manifest.inbound.is_none() {
        return Err(remote(
            "forbidden",
            "This channel does not report messages addressed to the person.",
        ));
    }
    if message.contract != iii_activity::channel::INBOUND_CONTRACT {
        return Err(remote("invalid_request", "Unknown message contract."));
    }
    if message.thread_ref.trim().is_empty() || message.message_ref.trim().is_empty() {
        return Err(remote(
            "invalid_request",
            "A message needs a thread_ref and a message_ref.",
        ));
    }
    let _one_at_a_time = ctx.messages.writer.lock().await;
    thread::receive(ctx, &found, message).await
}

// --- the functions --------------------------------------------------------------------------------

/// `control-plane::messages::thread`: both forms (A24).
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ThreadRequest {
    #[serde(default)]
    pub thread_id: Option<String>,
    /// The provider form of `transcript`: the thread's external id.
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// The newest messages or, with `before`, the ones just before it, oldest
    /// first. The answer says `earlier`: the next `before`, or null where the
    /// thread begins.
    #[serde(default)]
    pub newest: bool,
    #[serde(default)]
    pub before: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ThreadResponse {
    #[serde(flatten)]
    pub body: Value,
}

/// `control-plane::messages::send`: `{thread_id, text}` from the person, or the
/// provider form of `message` (`external_id`, `message_id`, `text`, `by`) from
/// the gateway and the chat.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SendRequest {
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub message_id: Option<String>,
    pub text: String,
    #[serde(default)]
    #[schemars(skip)]
    pub by: Option<Authority>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SendResponse {
    /// `completed` or `refused`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn person_only(ctx: &Ctx, by: &Authority) -> Result<(), Error> {
    let _ = ctx;
    if by.origin == Origin::Agent {
        return Err(remote(
            "forbidden",
            "Only the person sends a message; an agent asks the person.",
        ));
    }
    Ok(())
}

async fn send(ctx: &Arc<Ctx>, request: SendRequest) -> Result<SendResponse, Error> {
    // The gateway and the chat call as this worker and say who asked.
    let by = match request.by {
        Some(by) if ctx.messages.check.is_allowed(&ctx.iii).await => by,
        _ => crate::authority::current_in(ctx),
    };
    person_only(ctx, &by)?;
    let id = match (&request.thread_id, &request.external_id) {
        (Some(id), _) => id.clone(),
        (None, Some(external)) => thread::id_of_external(ctx, external)
            .ok_or_else(|| remote("not_found", "no such thread"))?,
        (None, None) => return Err(remote("invalid_request", "Name the thread.")),
    };
    let text = request.text.trim();
    if text.is_empty() || text.len() > MAX_INBOUND_TEXT {
        return Err(remote(
            "invalid_request",
            "Write the message (up to 24 KiB).",
        ));
    }
    let Some(thread) = thread::get(ctx, &id) else {
        return Err(remote("not_found", "no such thread"));
    };
    Ok(
        match actions::send_text(ctx, &thread, text, "person", &by).await {
            Ok(()) => SendResponse {
                status: "completed".into(),
                reason: None,
            },
            Err(reason) => SendResponse {
                status: "refused".into(),
                reason: Some(reason),
            },
        },
    )
}

/// Where an answer was given, as the `by` of a message says it.
pub fn where_of(by: &Authority) -> String {
    match by.origin {
        Origin::Cloud => "cloud".into(),
        Origin::Channel => "channel".into(),
        _ => "console".into(),
    }
}

/// The authority of the person's own answer in a channel.
pub fn in_channel(channel: &str, who: &str) -> Authority {
    Authority {
        origin: Origin::Channel,
        actor: Actor {
            id: Some(channel.to_owned()),
            person: Some(who.to_owned()),
            ..Actor::user()
        },
        via: None,
    }
}

/// `control-plane::messages::*`.
pub fn register(iii: &iii_sdk::IIIClient, ctx: &Arc<Ctx>) {
    register_async(
        iii,
        ctx,
        "messages::received",
        "A channel's worker reports a message addressed to the person. Only that worker.",
        |ctx, message: InboundMessage| async move { received(&ctx, message).await },
    );
    register_async(
        iii,
        ctx,
        "messages::thread",
        "A message thread: its messages, project, context, the agent's brief and a draft. Also the `transcript` of the provider `messages`.",
        |ctx, request: ThreadRequest| async move {
            let scope = crate::functions::read_scope(&ctx);
            thread::read(&ctx, request, scope).map(|body| ThreadResponse { body })
        },
    );
    register_async(
        iii,
        ctx,
        "messages::send",
        "Sends a message in a thread, as the person (the `message` of the provider `messages`). Never an agent.",
        |ctx, request: SendRequest| async move { send(&ctx, request).await },
    );
    brief::register(iii, ctx);
}

/// What boot does: what an older version kept is put right, the provider's row,
/// and the briefs that were being made.
pub fn start(ctx: &Arc<Ctx>) {
    if let Err(error) = ctx.store.with_tx(stored::put_right) {
        tracing::warn!(%error, "the messages kept from before stay as they are");
    }
    thread::register_provider(ctx);
    let ctx = ctx.clone();
    tokio::spawn(async move {
        thread::end_running(&ctx).await;
        brief::recover(&ctx, 0).await;
    });
}

/// What the minute's maintenance does: the threads that went quiet, and the
/// briefs a restart or a lost event left behind.
pub async fn maintain(ctx: &Arc<Ctx>) {
    thread::end_quiet(ctx);
    brief::recover(ctx, 60_000).await;
}

pub(crate) fn db_err(error: impl std::fmt::Display) -> Error {
    db(crate::store::StoreError(error.to_string()))
}
