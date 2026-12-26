//! The chat through iii cloud, encrypted end to end (company view §3): the
//! `chat` kind of `remote::execute`, the browsers' keys and the frames sealed
//! for them. iii cloud carries only ciphertext: a request opens here, with the
//! key of the browser that sealed it, and every answer leaves sealed for that
//! browser alone. Nothing the person wrote or the agent answered is stored in
//! this machine's database or written to the log.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_activity::channel;
use iii_activity::{
    Actor, Authority, CallerCheck, IIICLOUD_REFERENCE, MessageRequest, Origin, TranscriptRequest,
    now_ms,
};
use iii_sdk::{
    CallAction, CallRequest, Error, IIIClient, ObserverHandle, RegisterFunction, Source,
};
use rusqlite::{OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use super::remote::{Command, Outcome, UNSAID, completed, failed, refused};
use super::{Control, Grants, SharedProject, grants, seal, shared};
use crate::acted::{ANSWERED, MACHINE_WIDE, in_shared};
use crate::admission::{self, Asking, Verdict};
use crate::attention::asked;
use crate::chat::{Conversation, SESSION_KIND};
use crate::config;
use crate::ctx::Ctx;
use crate::functions::{event, register_async};
use crate::store::{Store, StoreError};
use crate::types::{AppliedFlag, AttentionRespondRequest, ChatKeyRow};
use crate::work::LaunchError;

/// The private event the `iii-cloud` worker observes: ciphertext only.
pub const FRAMES: &str = "control-plane::on-chat-frames";
/// Where `session::on-message-added` is observed into, only while a watch lives.
const WAKE: &str = "control-plane::on-chat-message";
const MESSAGE_ADDED: &str = "session::on-message-added";
/// The prefix of the item an older version raised for a key that was new on this machine.
const KEY_ITEM_PREFIX: &str = "control-plane:chat-key:";

/// How long a `watch` lasts unless the browser renews it.
const WATCH_MS: i64 = 5 * 60 * 1000;
/// The most conversations one browser looks at.
const MAX_WATCHES: i64 = 16;
/// How often watched conversations are read while someone looks, in case an event is lost.
const POLL: Duration = Duration::from_secs(3);
/// How long a request id is remembered against replay.
const SEEN_MS: i64 = 24 * 60 * 60 * 1000;
/// A request lives at most this long from `issued_at`.
const REQUEST_TTL_MS: i64 = 60_000;
/// The settings key of iii cloud's id for this machine, as the last request said it.
const CLOUD_MACHINE: &str = "chat_cloud_machine_id";
/// What the `conversations` frame lists at most.
const MAX_CONVERSATIONS: usize = 100;
/// Where a frame's list of messages is cut so that its plaintext stays under the seal's ceiling.
const FRAME_BUDGET: usize = 40 * 1024;
const MAX_MESSAGE_TEXT: usize = 24 * 1024;
const PAGE: u32 = 100;
/// The most activities one `names` asks about.
const MAX_NAMES: usize = 200;
/// The `chat_watches.conversation` of the watch of the list of conversations.
const LIST_WATCH: &str = "@conversations";

/// What the chat keeps between requests.
#[derive(Default)]
pub struct State {
    /// Wakes the watcher: a watch began, or a message was added.
    wake: Notify,
    /// The observer of `session::on-message-added`, while a watch is alive.
    observer: Mutex<Option<ObserverHandle>>,
    /// The `(key, item)` pairs already sent as `item` frames.
    sent_items: Mutex<HashSet<(String, String)>>,
    /// What each browser was told is open, by `(key, item)`, until it is told how that ended (D-142).
    told: Mutex<HashMap<(String, String), Told>>,
    /// The messages after the cursor of each watch that were already sent, by `(key, conversation)`.
    sent_messages: Mutex<HashMap<(String, String), Sent>>,
}

/// An item a browser holds: the conversation it was told in, and whether it knows that the item closed, only not
/// by whom.
#[derive(Clone)]
struct Told {
    conversation: Option<String>,
    closed: bool,
}

/// A digest of each message as it was last sent, by its id: never its text.
type Sent = HashMap<String, u64>;

impl State {
    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    /// An item was set or cleared. The browsers that hold it are told at once, watching or not.
    pub(crate) fn item_changed(&self, item: &str) {
        if self.told().keys().any(|(_, held)| held == item) {
            self.wake();
        }
    }

    fn told(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Told>> {
        self.told.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sent(&self) -> std::sync::MutexGuard<'_, HashSet<(String, String)>> {
        self.sent_items.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sent_messages(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Sent>> {
        self.sent_messages.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// --- the types iii cloud's worker sees ----------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChatKeyIn {
    pub id: String,
    pub public_key: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub created_at: Option<Value>,
}

/// `control-plane::federation::chat_keys`: every live key of the person's browsers.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChatKeysRequest {
    pub keys: Vec<ChatKeyIn>,
}

/// One sealed frame for one browser: the only thing the chat sends out.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FrameCipher {
    pub frame_id: String,
    pub key_id: String,
    pub enc: String,
    pub ct: String,
}

/// `control-plane::on-chat-frames`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChatFramesEvent {
    pub frames: Vec<FrameCipher>,
}

// --- the keys -------------------------------------------------------------------------------

pub(super) struct Key {
    pub(super) id: String,
    pub(super) public_key: String,
    pub(super) blocked_at: Option<i64>,
}

fn key_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Key> {
    Ok(Key {
        id: row.get(0)?,
        public_key: row.get(1)?,
        blocked_at: row.get(2)?,
    })
}

/// Every key iii cloud says is alive, the blocked ones included.
pub(super) fn live_keys(store: &Store) -> Result<Vec<Key>, StoreError> {
    store.with_conn(|c| {
        c.prepare("SELECT id, public_key, blocked_at FROM chat_keys ORDER BY created_at, id")?
            .query_map([], key_of)?
            .collect()
    })
}

fn key_row(store: &Store, id: &str) -> Option<Key> {
    store
        .with_conn(|c| {
            c.query_row(
                "SELECT id, public_key, blocked_at FROM chat_keys WHERE id = ?1",
                [id],
                key_of,
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// The browsers' keys as Sharing lists them (never the public key).
pub fn keys(store: &Store) -> Result<Vec<ChatKeyRow>, StoreError> {
    store.with_conn(|c| {
        let mut statement = c.prepare(
            "SELECT id, label, created_at, blocked_at, public_key FROM chat_keys ORDER BY created_at, id",
        )?;
        statement
            .query_map([], |r| {
                Ok(ChatKeyRow {
                    id: r.get(0)?,
                    label: r.get(1)?,
                    created_at: r.get(2)?,
                    blocked_at: r.get(3)?,
                    fingerprint: seal::fingerprint(&r.get::<_, String>(4)?).unwrap_or_default(),
                })
            })?
            .collect()
    })
}

fn clean_label(label: Option<&str>) -> Option<String> {
    let text: String = label?
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn valid_key_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `control-plane::federation::chat_keys`: replaces the list with iii cloud's, keeping what the
/// person blocked. A key that is not on the list is revoked. A new one works at once, and gets
/// the names of the work in the next pass; Sharing lists it, with Block.
pub async fn apply_keys(ctx: &Arc<Ctx>, request: ChatKeysRequest) -> Result<AppliedFlag, Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    let mut listed: Vec<(String, String, Option<String>, Option<i64>)> = Vec::new();
    for key in request.keys {
        if valid_key_id(&key.id)
            && seal::is_public_key(&key.public_key)
            && !listed.iter().any(|(id, ..)| *id == key.id)
        {
            listed.push((
                key.id,
                key.public_key,
                clean_label(key.label.as_deref()),
                key.created_at.as_ref().and_then(Value::as_i64),
            ));
        }
    }
    let now = now_ms();
    let (added, removed) = ctx
        .store
        .with_tx(|conn| {
            let known: Vec<(String, String)> = conn
                .prepare("SELECT id, public_key FROM chat_keys")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let mut added = false;
            for (id, public_key, label, created_at) in &listed {
                conn.execute(
                    "INSERT INTO chat_keys (id, public_key, label, created_at) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(id) DO UPDATE SET public_key = excluded.public_key, label = excluded.label",
                    params![id, public_key, label, created_at.unwrap_or(now)],
                )?;
                added |= !known.iter().any(|(k, public)| k == id && public == public_key);
            }
            let removed: Vec<String> = known
                .into_iter()
                .map(|(id, _)| id)
                .filter(|id| !listed.iter().any(|(listed_id, ..)| listed_id == id))
                .collect();
            for id in &removed {
                conn.execute("DELETE FROM chat_watches WHERE key_id = ?1", [id])?;
                conn.execute("DELETE FROM chat_keys WHERE id = ?1", [id])?;
            }
            Ok((added, removed))
        })
        .map_err(db)?;
    ctx.chat
        .sent()
        .retain(|(key, _)| !removed.iter().any(|gone| gone == key));
    if added {
        ctx.federation.announce_again();
    }
    Ok(AppliedFlag { applied: true })
}

/// A new browser no longer waits on the person (§5.1.8): what an older version left open goes.
async fn close_key_items(ctx: &Ctx) {
    let open: Vec<String> = ctx
        .store
        .with_conn(|c| {
            c.prepare("SELECT id FROM attention WHERE state = 'open' AND substr(id, 1, ?1) = ?2")?
                .query_map(
                    params![KEY_ITEM_PREFIX.len() as i64, KEY_ITEM_PREFIX],
                    |r| r.get(0),
                )?
                .collect()
        })
        .unwrap_or_default();
    for id in open {
        crate::attention::close_and_tell(ctx, &id, &crate::attention::itself(), "dismissed").await;
    }
}

/// Blocks, or allows again, one browser's key (only the person asks: `federation::set`), and
/// keeps who did it. The key stays: allowed again, the browser reads the names and chats with the
/// one it has.
pub(super) fn set_blocked(ctx: &Ctx, id: &str, blocked: bool) -> Result<(), Error> {
    let changed = ctx
        .store
        .with_tx(|conn| {
            let before: Option<(bool, Option<String>)> = conn
                .query_row(
                    "SELECT blocked_at IS NOT NULL, label FROM chat_keys WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((was, label)) = before else {
                return Ok(None);
            };
            if was == blocked {
                return Ok(Some(false));
            }
            conn.execute(
                "UPDATE chat_keys SET blocked_at = ?2 WHERE id = ?1",
                params![id, blocked.then(now_ms)],
            )?;
            if blocked {
                conn.execute("DELETE FROM chat_watches WHERE key_id = ?1", [id])?;
            }
            crate::commands::record_done(
                conn,
                &crate::authority::current_in(ctx),
                if blocked {
                    "browser.block"
                } else {
                    "browser.allow"
                },
                &json!({ "type": "browser", "id": id, "name": label }),
                None,
            )?;
            Ok(Some(true))
        })
        .map_err(db)?;
    match changed {
        None => return Err(remote("not_found", "no such browser key")),
        Some(false) => return Ok(()),
        Some(true) => {}
    }
    if blocked {
        ctx.chat.sent().retain(|(key, _)| key.as_str() != id);
    }
    ctx.federation.announce_again();
    Ok(())
}

fn remote(code: &str, message: impl Into<String>) -> Error {
    crate::functions::remote(code, message)
}

fn db(error: impl std::fmt::Display) -> Error {
    remote("database_error", error.to_string())
}

// --- the check of §3.7 ------------------------------------------------------------------------

/// What an operation decided: where the audit points, how it ended, and the frames the
/// browser gets (the `refused` frame of a refusal is made by [`answer`]).
struct Done {
    target: String,
    outcome: Outcome,
    frames: Vec<Value>,
}

/// A completed outcome: iii cloud gets the status and nothing else.
fn ok() -> Outcome {
    let mut outcome = completed(json!({}));
    outcome.result = None;
    outcome
}

impl Done {
    fn new(target: impl Into<String>, outcome: Outcome) -> Self {
        Self {
            target: target.into(),
            outcome,
            frames: Vec::new(),
        }
    }

    fn refused(target: impl Into<String>, reason: &str) -> Self {
        Self::new(target, refused(reason))
    }

    fn with(mut self, frame: Value) -> Self {
        self.frames.push(frame);
        self
    }
}

/// Everything an operation needs about the request it answers.
struct Asked<'a> {
    ctx: &'a Arc<Ctx>,
    key: &'a Key,
    request: &'a Value,
    /// The id of the message it carries: the first sending's when it goes again (D-310).
    msg_id: &'a str,
    /// The command that brought it.
    command: &'a str,
    grants: &'a Grants,
}

/// The authority of §3.7 point 8.
fn authority(key_id: &str, grant: &str) -> Authority {
    Authority {
        origin: Origin::Cloud,
        actor: Actor {
            kind: "cloud_user".into(),
            id: Some(key_id.to_owned()),
            session_id: None,
            activity_id: None,
            person: None,
            machine_grant: Some(grant.to_owned()),
        },
        via: None,
    }
}

fn audited(mut outcome: Outcome, op: Option<&str>) -> Outcome {
    outcome.audit_kind = Some(match op {
        Some(op) => format!("chat.{op}"),
        None => "chat".into(),
    });
    outcome
}

fn early(reason: &str) -> (String, Outcome) {
    (String::new(), audited(refused(reason), None))
}

/// The chat has its own grant, whatever Accept work says ("liberar tudo primeiro").
fn chat_on(grants: &Grants) -> bool {
    grants.chat
}

/// The `chat` kind of `remote::execute`: the checks of §3.7, in order.
pub(super) async fn judge(ctx: &Arc<Ctx>, command: &Command) -> (String, Outcome) {
    // 1 (the caller) and 2 (sharing) were checked by `remote::execute` and `remote::judge`.
    let grants = grants(&config::current(&ctx.policy));
    // 3.
    if !chat_on(&grants) {
        return early("grant_off");
    }
    let payload = &command.payload;
    let key_id = payload["key_id"].as_str().unwrap_or_default();
    let msg_id = payload["msg_id"].as_str().unwrap_or_default();
    // 4.
    let Some(key) = key_row(&ctx.store, key_id) else {
        return early("key_unknown");
    };
    if key.blocked_at.is_some() {
        return early("key_blocked");
    }
    // 5.
    let (Some(enc), Some(ct)) = (
        payload["sealed"]["enc"].as_str(),
        payload["sealed"]["ct"].as_str(),
    ) else {
        return early("cannot_open");
    };
    if !valid_msg_id(msg_id) {
        return early("cannot_open");
    }
    let Ok(opened) = seal::open_chat_request(
        &ctx.store,
        &key.public_key,
        (msg_id, &command.machine_id, key_id),
        enc,
        ct,
    ) else {
        return early("cannot_open");
    };
    // The opened request lives in this call only.
    let Ok(request) = serde_json::from_slice::<Value>(&opened) else {
        return early("cannot_open");
    };
    drop(opened);
    // 6.
    if request["v"] != 1
        || request["msg_id"] != msg_id
        || request["machine_id"] != command.machine_id.as_str()
        || request["key_id"] != key_id
    {
        return early("cannot_open");
    }
    let op = request["op"].as_str().unwrap_or_default().to_owned();
    let skew = i64::from(config::current(&ctx.policy).federation.clock_skew_s) * 1000;
    let now = now_ms();
    let (Some(issued), Some(expires)) = (
        request["issued_at"].as_i64(),
        request["expires_at"].as_i64(),
    ) else {
        return early("cannot_open");
    };
    let refuse = |reason: &str| Done::refused("", reason);
    if expires + skew < now {
        return answer(ctx, command, &key, msg_id, &op, refuse("expired")).await;
    }
    // A request that outlives a minute could outlive the memory of its id.
    if expires - issued > REQUEST_TTL_MS || issued > now + skew {
        return answer(ctx, command, &key, msg_id, &op, refuse("invalid_input")).await;
    }
    // "Try again" of a message nobody knows arrived names its first sending.
    let first = match &request["again"] {
        Value::Null => msg_id,
        Value::String(first) if valid_msg_id(first) => first,
        _ => return answer(ctx, command, &key, msg_id, &op, refuse("invalid_input")).await,
    };
    if !remember(ctx, msg_id, first, key_id, now) {
        return answer(ctx, command, &key, msg_id, &op, refuse("duplicate")).await;
    }
    let _ = ctx.store.set_setting(CLOUD_MACHINE, &command.machine_id);
    // 7.
    let asked = Asked {
        ctx,
        key: &key,
        request: &request,
        msg_id: first,
        command: &command.id,
        grants: &grants,
    };
    let done = match op.as_str() {
        "conversations" => conversations(&asked),
        "open" => open(&asked).await,
        "send" => send(&asked).await,
        "read" => read(&asked).await,
        "watch" => watch(&asked),
        "item" => item_op(&asked).await,
        "respond" => respond(&asked).await,
        "names" => names(&asked),
        "link" => link(&asked).await,
        "deploy_fix" => deploy_fix(&asked).await,
        "check_fix" => check_fix(&asked).await,
        "cancel_fix" => cancel_fix(&asked).await,
        _ => refuse("invalid_input"),
    };
    answer(ctx, command, &key, msg_id, &op, done).await
}

/// Seals the frames of an answer and sends them; what iii cloud gets back is the status and the
/// reason only.
async fn answer(
    ctx: &Arc<Ctx>,
    command: &Command,
    key: &Key,
    msg_id: &str,
    op: &str,
    done: Done,
) -> (String, Outcome) {
    let Done {
        target,
        outcome,
        mut frames,
    } = done;
    let reason = outcome.reason.as_deref().unwrap_or_default();
    // A repeat or a stale request gets no frame: the original was answered.
    let silent = matches!(reason, "duplicate" | "expired");
    if outcome.status != "completed" {
        let code = if reason.is_empty() {
            outcome.status
        } else {
            reason
        };
        frames = vec![json!({ "type": "refused", "reason": code })];
    } else if frames.is_empty() {
        frames.push(json!({ "type": "ack" }));
    }
    if !silent {
        // Told once the frame is sealed, or its end could be numbered before it.
        let held = frames.iter().find_map(|f| still_held(&f["item"]));
        emit(ctx, &command.machine_id, key, Some(msg_id), frames);
        if let Some((item, closed)) = held {
            let told = Told {
                conversation: None,
                closed,
            };
            ctx.chat.told().insert((key.id.clone(), item), told);
            // It may have closed since it was read.
            ctx.chat.wake();
        }
    }
    let op = matches!(
        op,
        "conversations"
            | "open"
            | "send"
            | "read"
            | "watch"
            | "item"
            | "respond"
            | "names"
            | "link"
            | "deploy_fix"
            | "check_fix"
            | "cancel_fix"
    )
    .then_some(op);
    (target, audited(outcome, op))
}

/// The id of an item whose end the browser is still to be told, and whether it knows that it closed.
fn still_held(item: &Value) -> Option<(String, bool)> {
    let closed = item["outcome"] == "closed";
    if !closed && item["state"] != "open" {
        return None;
    }
    Some((item["item_id"].as_str()?.to_owned(), closed))
}

fn valid_msg_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128
}

/// Records the request id against replay; `false` when it was seen. The `first` sending of the same message is a
/// repeat too from here on, were it to arrive late.
fn remember(ctx: &Ctx, msg_id: &str, first: &str, key_id: &str, now: i64) -> bool {
    ctx.store
        .with_tx(|conn| {
            conn.execute("DELETE FROM chat_seen WHERE at < ?1", [now - SEEN_MS])?;
            let mut keep = conn.prepare(
                "INSERT OR IGNORE INTO chat_seen (msg_id, key_id, at) VALUES (?1, ?2, ?3)",
            )?;
            let is_new = keep.execute(params![msg_id, key_id, now])? == 1;
            if is_new && first != msg_id {
                keep.execute(params![first, key_id, now])?;
            }
            Ok(is_new)
        })
        .unwrap_or(false)
}

// --- frames ------------------------------------------------------------------------------------

/// The next `seq` of a key: one counter per (machine, key) (A1).
fn next_seq(ctx: &Ctx, key_id: &str) -> Option<i64> {
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "UPDATE chat_keys SET seq = seq + 1 WHERE id = ?1 RETURNING seq",
                [key_id],
                |r| r.get(0),
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// Seals each body as a frame for `key` and returns the ciphertexts.
fn seal_frames(
    ctx: &Ctx,
    machine_id: &str,
    key: &Key,
    in_reply_to: Option<&str>,
    bodies: Vec<Value>,
) -> Vec<FrameCipher> {
    let mut sealed = Vec::new();
    for body in bodies {
        let Some(seq) = next_seq(ctx, &key.id) else {
            break;
        };
        let frame_id = uuid::Uuid::new_v4().to_string();
        let mut frame = json!({
            "v": 1, "frame_id": frame_id, "machine_id": machine_id, "key_id": key.id,
            "seq": seq, "at": now_ms(),
        });
        if let Some(msg) = in_reply_to {
            frame["in_reply_to"] = json!(msg);
        }
        if let (Some(into), Some(from)) = (frame.as_object_mut(), body.as_object()) {
            for (name, value) in from {
                into.insert(name.clone(), value.clone());
            }
        }
        let Ok(bytes) = serde_json::to_vec(&frame) else {
            continue;
        };
        if let Ok((enc, ct)) = seal::seal_chat_frame(
            &ctx.store,
            &key.public_key,
            (&frame_id, machine_id, &key.id),
            &bytes,
        ) {
            sealed.push(FrameCipher {
                frame_id,
                key_id: key.id.clone(),
                enc,
                ct,
            });
        }
    }
    sealed
}

/// Seals and sends the answer to a request. Nothing is sealed when nobody observes the frames:
/// the sequence numbers are not spent on frames that go nowhere.
fn emit(
    ctx: &Arc<Ctx>,
    machine_id: &str,
    key: &Key,
    in_reply_to: Option<&str>,
    bodies: Vec<Value>,
) {
    if !ctx.iii.is_observed(FRAMES) {
        return;
    }
    send_frames(ctx, seal_frames(ctx, machine_id, key, in_reply_to, bodies));
}

fn send_frames(ctx: &Arc<Ctx>, frames: Vec<FrameCipher>) {
    if frames.is_empty() {
        return;
    }
    let iii: Arc<IIIClient> = ctx.iii.clone();
    tokio::spawn(async move {
        let request = CallRequest {
            function_id: FRAMES.to_owned(),
            payload: json!(ChatFramesEvent { frames }),
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(error) = iii.call(request).await {
            tracing::warn!(%error, "chat frames event failed");
        }
    });
}

/// The start of `text` that takes at most [`MAX_MESSAGE_TEXT`] in a frame, where a quote and the end of a line are two
/// bytes each: a message has two of these, and one frame has to hold it.
fn that_fits(text: &str) -> &str {
    let mut size = 0;
    let over = text.char_indices().find(|(_, c)| {
        size += match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            c if c.is_ascii_control() => 6,
            c => c.len_utf8(),
        };
        size > MAX_MESSAGE_TEXT
    });
    over.map_or(text, |(at, _)| &text[..at])
}

/// Splits messages into frame bodies whose plaintext stays under the seal's ceiling. A text
/// that is too long loses its end, and so does the whole that the agent read (`told`): it
/// begins with the line that says which fix it is of.
fn messages_frames(conversation: &str, messages: Vec<Value>, cursor: Option<&str>) -> Vec<Value> {
    let mut groups: Vec<Vec<Value>> = vec![Vec::new()];
    let mut size = 0;
    for mut message in messages {
        for part in ["text", "told"] {
            let whole = message[part].as_str().unwrap_or_default();
            let fits = that_fits(whole);
            if fits.len() < whole.len() {
                message[part] = json!(fits);
            }
        }
        let bytes = message.to_string().len();
        if size + bytes > FRAME_BUDGET && !groups.last().is_some_and(Vec::is_empty) {
            groups.push(Vec::new());
            size = 0;
        }
        size += bytes;
        if let Some(group) = groups.last_mut() {
            group.push(message);
        }
    }
    let last = groups.len() - 1;
    groups
        .into_iter()
        .enumerate()
        .map(|(i, group)| {
            let mut body =
                json!({ "type": "messages", "conversation": conversation, "messages": group });
            if i == last
                && let Some(cursor) = cursor
            {
                body["cursor"] = json!(cursor);
            }
            body
        })
        .collect()
}

// --- conversations -------------------------------------------------------------------------------

/// A conversation this machine lets iii cloud talk to.
struct Allowed {
    activity_id: String,
    namespace: String,
    provider: String,
    external_id: String,
}

/// The conversation of §3.7: one iii cloud opened, or a root session with `message` in a shared
/// project.
fn allowed(ctx: &Ctx, conversation: &str) -> Result<Allowed, &'static str> {
    let info = ctx
        .store
        .with_conn(|c| crate::commands::info(c, conversation))
        .ok()
        .flatten()
        .filter(|i| i.kind == SESSION_KIND || i.kind == crate::messages::KIND)
        .ok_or("not_allowed")?;
    let by_cloud: Option<(String, Option<String>)> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT scope, project_id FROM chat_scopes WHERE activity_id = ?1 AND created_by = 'cloud'",
                [conversation],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
        .ok()
        .flatten();
    let chosen = shared(&ctx.store);
    match by_cloud {
        // What the person stopped sharing is not read any more (D61).
        Some((scope, project)) => {
            if scope == "project" && !project.as_ref().is_some_and(|p| chosen.contains_key(p)) {
                return Err("project_not_shared");
            }
        }
        None => {
            let in_shared = info
                .project_id
                .as_ref()
                .is_some_and(|p| chosen.contains_key(p));
            let messages = info.capabilities.iter().any(|c| c == "message");
            if info.parent_id.is_some() || !in_shared || !messages {
                return Err("not_allowed");
            }
        }
    }
    Ok(Allowed {
        activity_id: info.id,
        namespace: info.namespace,
        provider: info.provider,
        external_id: info.external_id,
    })
}

/// The function a connected provider registered for `what` (`message` or `transcript`).
fn provider_function(ctx: &Ctx, conversation: &Allowed, what: &str) -> Option<String> {
    ctx.store
        .with_conn(|c| {
            crate::store::rows::provider_get(c, &conversation.namespace, &conversation.provider)
        })
        .ok()
        .flatten()
        .filter(|p| p.status == "connected")
        .and_then(|p| p.manifest)
        .and_then(|m| m[what].as_str().map(str::to_owned))
}

fn conversation_of<'a>(asked: &'a Asked<'_>) -> &'a str {
    asked.request["conversation"].as_str().unwrap_or_default()
}

type SessionRow = (
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    Option<String>,
    bool,
);

/// What the `conversations` frame lists: the conversations iii cloud opened and the root sessions
/// of the shared projects that take messages, each with whether an item waits on the person.
fn list_conversations(ctx: &Ctx) -> Vec<Value> {
    let chosen = shared(&ctx.store);
    let rows: Vec<SessionRow> = ctx
        .store
        .with_conn(|c| {
            let mut statement = c.prepare(
                "SELECT a.id, COALESCE(a.name, a.label, ''), a.project_id, COALESCE(a.observed_state, ''),
                        a.started_from, COALESCE(a.capabilities, '[]'), s.scope,
                        EXISTS (SELECT 1 FROM attention t JOIN activities x ON x.id = t.activity_id
                                WHERE t.state = 'open' AND (x.id = a.id OR x.root_id = a.id))
                 FROM activities a
                 LEFT JOIN chat_scopes s ON s.activity_id = a.id AND s.created_by = 'cloud'
                 WHERE a.kind = ?1 AND a.parent_id IS NULL
                 ORDER BY COALESCE(a.updated_at, 0) DESC, a.id LIMIT 400",
            )?;
            statement
                .query_map([SESSION_KIND], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                })?
                .collect()
        })
        .unwrap_or_default();
    let mut listed = Vec::new();
    for (id, title, project, state, started_from, capabilities, cloud_scope, waits) in rows {
        let project_shared = project.as_ref().is_some_and(|p| chosen.contains_key(p));
        let visible = match &cloud_scope {
            Some(scope) => scope != "project" || project_shared,
            None => project_shared && capabilities.contains("\"message\""),
        };
        if !visible {
            continue;
        }
        let mut entry = json!({
            "conversation": id,
            "title": title.chars().take(120).collect::<String>(),
            "state": state,
            "started_from": started_from.or_else(|| cloud_scope.as_ref().map(|_| "cloud".to_owned())),
            "waits": waits,
        });
        if let Some(name) = project.as_ref().and_then(|p| chosen.get(p)) {
            entry["project"] = json!(name.name);
        }
        listed.push(entry);
        if listed.len() == MAX_CONVERSATIONS {
            break;
        }
    }
    listed
}

fn conversations(asked: &Asked<'_>) -> Done {
    let listed = list_conversations(asked.ctx);
    Done::new("", ok()).with(json!({ "type": "conversations", "conversations": listed }))
}

/// What names the conversation that this message of this browser opens, and nothing of either.
fn once(key_id: &str, msg_id: &str) -> String {
    let digest = Sha256::digest(json!([key_id, msg_id]).to_string());
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

async fn open(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let request = asked.request;
    let text = request["text"].as_str().unwrap_or_default();
    let chosen = shared(&ctx.store);
    let (scope, project) = match request["scope"]["type"].as_str() {
        Some("machine") => ("shared", None),
        Some("project") => ("project", request["scope"]["project_id"].as_str()),
        _ => return Done::refused("", "invalid_input"),
    };
    if text.trim().is_empty() {
        return Done::refused("", "invalid_input");
    }
    let target = project.unwrap_or("machine").to_owned();
    // A project must be shared; the machine's scope needs at least one shared project (D61).
    if chosen.is_empty() || project.is_some_and(|p| !chosen.contains_key(p)) {
        return Done::refused(target, "project_not_shared");
    }
    let once = once(&asked.key.id, asked.msg_id);
    let opened = crate::chat::opened(&ctx.store, &once);
    match opened {
        Ok(crate::chat::Opened::Yes(conversation)) => return has_opened(target, conversation),
        // Let in already: it may be what the machine is busy with.
        Ok(crate::chat::Opened::Begun) => {}
        Ok(crate::chat::Opened::No) => {
            if let Some(refused) = not_admitted(ctx, &target, project, &chosen) {
                return refused;
            }
        }
        Err(_) => return Done::new(target, failed("failed")),
    }
    let launched = crate::chat::open(
        ctx,
        Conversation {
            scope: scope.into(),
            project_id: project.map(str::to_owned),
            activity_id: None,
            created_by: "cloud".into(),
            message: text.to_owned(),
            title: None,
            agent: None,
            by: authority(&asked.key.id, "chat"),
            started_from: "cloud".into(),
            started_from_ref: Some(asked.msg_id.to_owned()),
            once: Some(once),
        },
    )
    .await;
    match launched {
        Ok(launched) => has_opened(target, launched.activity_id),
        // Only the code leaves; the provider's words may repeat what the person wrote.
        Err(LaunchError::Refused(code, _)) => Done::refused(target, &code),
        Err(LaunchError::Unavailable) => Done::refused(target, "provider_unavailable"),
        Err(LaunchError::Failed(_)) => Done::new(target, failed("start_failed")),
    }
}

fn has_opened(target: String, conversation: String) -> Done {
    let ack = json!({ "type": "ack", "conversation": conversation });
    let mut outcome = ok();
    outcome.activity_id = Some(conversation);
    Done::new(target, outcome).with(ack)
}

/// Admission, as work of iii cloud: it can start now, or it is refused (D44).
fn not_admitted(
    ctx: &Ctx,
    target: &str,
    project: Option<&str>,
    chosen: &BTreeMap<String, SharedProject>,
) -> Option<Done> {
    let cfg = config::current(&ctx.policy);
    let asking = Asking {
        activity_id: String::new(),
        kind: SESSION_KIND.to_owned(),
        class: admission::classify(&cfg.classes, SESSION_KIND, None, None),
        project_id: project.map(str::to_owned),
        project_name: project
            .and_then(|p| chosen.get(p))
            .map(|p| p.name.to_lowercase()),
        priority: "user_initiated".into(),
        person: false,
    };
    match admission::check(ctx, &asking) {
        Ok(Verdict::Granted) => None,
        Ok(Verdict::Approval(_) | Verdict::Denied(_)) => Some(Done::refused(target, "budget")),
        Ok(Verdict::Queued(_)) => Some(Done::refused(target, "busy")),
        Err(_) => Some(Done::new(target, failed("failed"))),
    }
}

/// A reason a provider gave, when it is a short code and not words.
fn code_of(reason: Option<&str>) -> Option<String> {
    reason
        .filter(|r| {
            !r.is_empty()
                && r.len() <= 40
                && r.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .map(str::to_owned)
}

async fn send(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let id = conversation_of(asked).to_owned();
    let text = asked.request["text"].as_str().unwrap_or_default();
    let conversation = match allowed(ctx, &id) {
        Ok(c) => c,
        Err(code) => return Done::refused(id, code),
    };
    if text.trim().is_empty() {
        return Done::refused(id, "invalid_input");
    }
    let Some(function) = provider_function(ctx, &conversation, "message") else {
        return Done::refused(id, "not_allowed");
    };
    let message = MessageRequest {
        external_id: conversation.external_id,
        message_id: asked.msg_id.to_owned(),
        text: text.to_owned(),
        by: authority(&asked.key.id, "chat"),
    };
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: function,
            payload: json!(message),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await;
    match answer {
        Ok(answer) if matches!(answer["status"].as_str(), Some("completed" | "accepted")) => {
            Done::new(id.clone(), ok()).with(json!({ "type": "ack", "conversation": id }))
        }
        Ok(answer) => Done::refused(
            id,
            &code_of(answer["reason"].as_str()).unwrap_or_else(|| "not_allowed".into()),
        ),
        Err(_) => Done::new(id, failed("send_failed")),
    }
}

/// The messages after `after`, and the cursor to read on from.
async fn transcript(
    ctx: &Ctx,
    conversation: &Allowed,
    after: Option<&str>,
    limit: u32,
) -> Result<(Vec<Value>, Option<String>), ()> {
    let request = TranscriptRequest {
        after: after.map(str::to_owned),
        limit: Some(limit),
        ..Default::default()
    };
    let page = page(ctx, conversation, request, None).await?;
    Ok((page.messages, page.cursor))
}

/// What a provider answered of a conversation.
struct Page {
    messages: Vec<Value>,
    cursor: Option<String>,
    /// As in [`iii_activity::TranscriptResponse`]: `None` from one that only reads forward.
    earlier: Option<Option<String>>,
}

/// One page of a conversation. `until` is when the message after it was said, for a page the
/// conversation is known to go on from.
async fn page(
    ctx: &Ctx,
    conversation: &Allowed,
    request: TranscriptRequest,
    until: Option<i64>,
) -> Result<Page, ()> {
    let function = provider_function(ctx, conversation, "transcript").ok_or(())?;
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: function,
            payload: json!(TranscriptRequest {
                external_id: conversation.external_id.clone(),
                ..request
            }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .map_err(|_| ())?;
    let mut messages = answer["messages"].as_array().cloned().unwrap_or_default();
    // The person's words, without the block this machine put on top of them, and the agent's as
    // words, never as the object a program asked it for.
    for message in &mut messages {
        let Some(text) = message["text"].as_str() else {
            continue;
        };
        let said = if message["role"] == "person" {
            crate::chat::without_context(text).to_owned()
        } else {
            iii_activity::spoken(text).into_owned()
        };
        message["text"] = Value::String(said);
    }
    // What the conversation's actions did goes with the message that called them (§3.3).
    crate::acted::for_messages(&ctx.store, &conversation.activity_id, &mut messages, until);
    let earlier = answer
        .get("earlier")
        .map(|cursor| cursor.as_str().map(str::to_owned));
    // A provider that gives no cursor is read on from the id of the last message.
    let last = messages.last().filter(|_| earlier.is_none());
    let cursor = answer["cursor"]
        .as_str()
        .or_else(|| last.and_then(|m| m["id"].as_str()))
        .map(str::to_owned);
    Ok(Page {
        messages,
        cursor,
        earlier,
    })
}

/// The messages after `after`; the ones just before `before`; or, with neither, the newest
/// (D-80). `earlier` in an answer is what says that this machine reads backwards: the next
/// `before`, or `null` where the conversation begins. It is not there when the conversation's
/// provider only reads forward, and the answer is then the oldest messages, as it always was.
async fn read(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let id = conversation_of(asked).to_owned();
    let conversation = match allowed(ctx, &id) {
        Ok(c) => c,
        Err(code) => return Done::refused(id, code),
    };
    let limit = asked.request["limit"]
        .as_u64()
        .map_or(50, |l| l.clamp(1, 200)) as u32;
    let given = |name: &str| asked.request[name].as_str().filter(|c| !c.is_empty());
    let mut done = Done::new(id.clone(), ok());
    if let Some(after) = given("after") {
        if given("before").is_some() {
            return Done::refused(id, "invalid_input");
        }
        let Ok((messages, cursor)) = transcript(ctx, &conversation, Some(after), limit).await
        else {
            return Done::new(id, failed("read_failed"));
        };
        // With no new message the cursor stays where the browser had it.
        let cursor = cursor.filter(|_| !messages.is_empty());
        let cursor = cursor.as_deref().unwrap_or(after);
        done.frames = messages_frames(&id, messages, Some(cursor));
        return done;
    }
    // When the oldest message the browser has was said goes with the provider's cursor.
    let before: Option<(Option<i64>, String)> = match given("before").map(serde_json::from_str) {
        Some(Err(_)) => return Done::refused(id, "invalid_input"),
        Some(Ok(before)) => Some(before),
        None => None,
    };
    let (until, before) = before.map_or((None, None), |(at, cursor)| (at, Some(cursor)));
    let older = before.is_some();
    let request = TranscriptRequest {
        limit: Some(limit),
        newest: true,
        before,
        ..Default::default()
    };
    let page = match page(ctx, &conversation, request, until).await {
        // A provider that ignored `before` gave messages the browser did not ask for.
        Ok(page) if !older || page.earlier.is_some() => page,
        _ => return Done::new(id, failed("read_failed")),
    };
    let oldest = page.messages.first().and_then(|m| m["at"].as_i64());
    let cursor = page.cursor.filter(|_| !older);
    done.frames = messages_frames(&id, page.messages, cursor.as_deref());
    if let (Some(earlier), Some(last)) = (page.earlier, done.frames.last_mut()) {
        last["earlier"] = earlier.map_or(Value::Null, |cursor| {
            json!(json!([oldest.or(until), cursor]).to_string())
        });
    }
    done
}

fn watch(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let id = conversation_of(asked).to_owned();
    // `conversation: null` watches the list of conversations (the live chips of the agents).
    if id.is_empty() {
        return watch_row(asked, LIST_WATCH, None);
    }
    let conversation = match allowed(ctx, &id) {
        Ok(c) => c,
        Err(code) => return Done::refused(id, code),
    };
    if provider_function(ctx, &conversation, "transcript").is_none() {
        return Done::refused(id, "not_allowed");
    }
    let after = asked.request["after"].as_str().filter(|a| !a.is_empty());
    watch_row(asked, &id, after)
}

/// Starts or renews a watch of `id`, a conversation or [`LIST_WATCH`].
fn watch_row(asked: &Asked<'_>, id: &str, after: Option<&str>) -> Done {
    let ctx = asked.ctx;
    let id = id.to_owned();
    let now = now_ms();
    let kept = ctx.store.with_tx(|conn| {
        // A watch that is alive is renewed and keeps its cursor; a new one starts at `after`
        // (the beginning without it).
        let renewed = conn.execute(
            "UPDATE chat_watches SET expires_at = ?3 WHERE key_id = ?1 AND conversation = ?2 AND expires_at >= ?4",
            params![asked.key.id, id, now + WATCH_MS, now],
        )?;
        if renewed == 1 {
            return Ok(true);
        }
        let open: i64 = conn.query_row(
            "SELECT COUNT(*) FROM chat_watches WHERE key_id = ?1 AND expires_at >= ?2 AND conversation != ?3",
            params![asked.key.id, now, id],
            |r| r.get(0),
        )?;
        if open >= MAX_WATCHES {
            return Ok(false);
        }
        conn.execute(
            "INSERT OR REPLACE INTO chat_watches (key_id, conversation, cursor, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![asked.key.id, id, after, now + WATCH_MS],
        )?;
        // It starts over: nothing was sent to it yet.
        ctx.chat
            .sent_messages()
            .remove(&(asked.key.id.clone(), id.clone()));
        Ok(true)
    });
    match kept {
        Ok(true) => {
            ctx.chat.wake();
            let mut ack = json!({ "type": "ack" });
            if id != LIST_WATCH {
                ack["conversation"] = json!(id);
            }
            Done::new(id, ok()).with(ack)
        }
        Ok(false) => Done::refused(id, "busy"),
        Err(_) => Done::new(id, failed("failed")),
    }
}

// --- names -------------------------------------------------------------------------------------------

/// The names of older work, for the days the sealed set does not cover (§5.1.6).
fn names(asked: &Asked<'_>) -> Done {
    let ids: Option<BTreeSet<String>> = asked.request["activity_ids"]
        .as_array()
        .filter(|ids| ids.len() <= MAX_NAMES)
        .and_then(|ids| {
            ids.iter()
                .map(|id| id.as_str().map(str::to_owned))
                .collect()
        });
    let Some(ids) = ids else {
        return Done::refused("", "invalid_input");
    };
    let projects = shared(&asked.ctx.store);
    match super::names::of_activities(asked.ctx, &projects, &ids) {
        Ok(found) => {
            let mut done = Done::new("", ok());
            done.frames = names_frames(found);
            done
        }
        Err(_) => Done::new("", failed("read_failed")),
    }
}

/// The names in as many frames as the seal's ceiling asks for, at least one.
fn names_frames(names: BTreeMap<String, String>) -> Vec<Value> {
    let mut frames = vec![json!({ "type": "names", "names": {} })];
    let mut size = 0;
    for (id, name) in names {
        let bytes = json!([id, name]).to_string().len();
        if size > 0 && size + bytes > FRAME_BUDGET {
            frames.push(json!({ "type": "names", "names": {} }));
            size = 0;
        }
        size += bytes;
        if let Some(frame) = frames.last_mut() {
            frame["names"][id] = json!(name);
        }
    }
    frames
}

// --- link --------------------------------------------------------------------------------------------

/// The person corrects which iii cloud projects a shared project belongs to (§6.1.6), with the
/// body of `federation::set`'s `cloud_links`.
async fn link(asked: &Asked<'_>) -> Done {
    let changes: Option<super::cloud::Changes> =
        serde_json::from_value(asked.request["cloud_links"].clone())
            .ok()
            .filter(|changes: &super::cloud::Changes| !changes.is_empty());
    let Some(changes) = changes else {
        return Done::refused("", "invalid_input");
    };
    let target = changes.keys().next().cloned().unwrap_or_default();
    let chosen = shared(&asked.ctx.store);
    if changes.keys().any(|project| !chosen.contains_key(project)) {
        return Done::refused(target, "project_not_shared");
    }
    match super::link_cloud(asked.ctx, changes).await {
        Ok(()) => Done::new(target, ok()),
        Err(Error::Remote { code, .. }) => {
            let code = match code.as_str() {
                "invalid_request" => "invalid_input",
                known @ ("not_found" | "signed_out" | "unreachable" | "cloud_error"
                | "worker_missing" | "worker_silent") => known,
                _ => "failed",
            };
            Done::refused(target, code)
        }
        Err(_) => Done::new(target, failed("failed")),
    }
}

// --- deploy_fix --------------------------------------------------------------------------------------

/// The person puts a fix that is ready live (§6.2.6). It takes a merge and a push, longer than
/// they wait for an answer: how it went is in the names (`fixes[…].deploy`).
async fn deploy_fix(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let activity = asked.request["activity_id"].as_str().unwrap_or_default();
    // It acts on this machine, as an answer to an approval does.
    if asked.grants.remote_commands < Control::Respond {
        return Done::refused(activity, "grant_off");
    }
    if !super::remote::in_shared_project(ctx, activity) {
        return Done::refused(activity, "project_not_shared");
    }
    let by = authority(&asked.key.id, "respond");
    let mut environment = asked.request["environment_id"].as_str().map(str::to_owned);
    let mut about = None;
    // The one the person pressed, and no other that got ready meanwhile.
    if let Some(handoff) = asked.request["handoff_id"].as_str() {
        let Some(place) = super::fixes::place_of(ctx, activity, handoff) else {
            return Done::refused(activity, "not_ready");
        };
        (environment, about) = (Some(place.0), Some(place.1));
    }
    let (environment, about) = (environment.as_deref(), about.as_deref());
    let of = (environment, about, None);
    match crate::attention::put_live(ctx, activity, of, &by).await {
        Ok(()) => Done::new(activity, ok()),
        Err(code) if code == super::fixes::ON_MESSAGE => {
            let says = super::fixes::ON_MESSAGE_SAYS;
            Done::new(activity, super::remote::refused_with("not_ready", says))
        }
        Err(code) => Done::refused(activity, &code),
    }
}

// --- check_fix ---------------------------------------------------------------------------------------

/// The person asks the agent of a ready fix to check it again, after its deploy was refused for something
/// the agent can put right: "Ask to check it again" of its item, from their browser. This machine writes
/// the message, and the browser sends no text.
async fn check_fix(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let of = |field: &str| asked.request[field].as_str().unwrap_or_default();
    let (activity, handoff) = (of("activity_id"), of("handoff_id"));
    if asked.grants.remote_commands < Control::Respond {
        return Done::refused(activity, "grant_off");
    }
    if !super::remote::in_shared_project(ctx, activity) {
        return Done::refused(activity, "project_not_shared");
    }
    let place = super::fixes::place_of(ctx, activity, handoff);
    let project = super::fixes::conversation_of(ctx, handoff).and_then(|(_, project)| project);
    let (Some((environment, about)), Some(project)) = (place, project) else {
        return Done::refused(activity, "not_ready");
    };
    if environment != of("environment_id") {
        return Done::refused(activity, "not_ready");
    }
    let by = authority(&asked.key.id, "respond");
    let press = super::fixes::Press::Cloud {
        command: asked.command.to_owned(),
        project,
    };
    let at = (&*environment, &*about);
    match crate::attention::check_fix(ctx, activity, at, &by, press).await {
        Ok(()) => Done::new(activity, ok()),
        Err(code) => Done::refused(activity, code),
    }
}

// --- cancel_fix --------------------------------------------------------------------------------------

/// The person ends a fix that waits for another agent, or for them. It is its own operation: a stop of
/// the conversation stops the agent that works there, and one at work is refused here.
async fn cancel_fix(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let handoff = asked.request["handoff_id"].as_str().unwrap_or_default();
    if asked.grants.remote_commands < Control::Respond {
        return Done::refused("", "grant_off");
    }
    let Some((activity, project)) = super::fixes::conversation_of(ctx, handoff) else {
        return Done::refused("", "not_found");
    };
    let shared = super::shared(&ctx.store);
    if !project.is_some_and(|p| shared.contains_key(&p)) {
        return Done::refused(activity, "project_not_shared");
    }
    match super::fixes::cancel(ctx, handoff).await {
        Ok(()) => Done::new(activity, ok()),
        Err(code) => Done::refused(activity, code),
    }
}

// --- item --------------------------------------------------------------------------------------------

/// Who closed an item, when a person or an agent did.
fn signed(resolved_by: Option<&str>) -> Option<Value> {
    let by: Value = serde_json::from_str(resolved_by?).ok()?;
    (by["origin"].is_string() && by["actor"]["type"] != "system").then_some(by)
}

/// Where an item was answered, for the words "Answered on the machine".
fn resolved_in(by: &Value) -> String {
    match by["origin"].as_str().unwrap_or_default() {
        "local" => "Answered on the machine".to_owned(),
        "cloud" => "Answered in iii cloud".to_owned(),
        "channel" => format!(
            "Answered in {}",
            crate::acted::channel_name(by["actor"]["id"].as_str().unwrap_or("a channel"))
        ),
        _ => CLOSED.to_owned(),
    }
}

const CLOSED: &str = "Closed on the machine";

/// The `item` of a frame once it closed: what was decided, where, and, for a question, the answer (D-142). It is
/// sealed for the browser and kept nowhere.
async fn closed_body(ctx: &Ctx, item: &str, row: &ItemNow) -> Value {
    let by = signed(row.resolved_by.as_deref());
    let outcome = match (by.is_some(), row.kind.as_str(), row.state.as_str()) {
        (false, ..) => "closed",
        (_, "approval", "dismissed") => "denied",
        (_, "approval", _) => "approved",
        (_, _, "dismissed") => "dismissed",
        _ => "answered",
    };
    let resolved_in = match &by {
        None => CLOSED.to_owned(),
        Some(_) if row.kind == crate::messages::ITEM_KIND => {
            crate::messages::thread::resolved_in(ctx, item, &row.state)
        }
        Some(by) => resolved_in(by),
    };
    let mut body = json!({
        "item_id": item, "kind": row.kind, "state": "done", "outcome": outcome, "resolved_in": resolved_in,
    });
    if row.kind == "question"
        && outcome == "answered"
        && let Ok(Some(answer)) = answer_of(ctx, item, &row.external_id).await
    {
        body["answer"] = json!(answer);
    }
    body
}

/// What the person answered to a question, in the words of its options or their own.
async fn answer_of(ctx: &Ctx, item: &str, session: &str) -> Result<Option<String>, Error> {
    let entry = ask_entry(ctx, item, session, None).await?;
    Ok(entry.and_then(|entry| words_of(&entry)))
}

/// The same, once it will not change: an error while the harness still takes the answer.
pub(super) async fn settled_answer(
    ctx: &Ctx,
    item: &str,
    session: &str,
) -> Result<Option<String>, Error> {
    match ask_entry(ctx, item, session, None).await? {
        Some(entry) if entry["state"] != "answered" => {
            Err(remote("not_answered", "the harness has no answer yet"))
        }
        entry => Ok(entry.and_then(|entry| words_of(&entry))),
    }
}

/// Of several questions, every one left to the agent.
const ALL_LEFT: &str = "Left to the agent";

/// The answer in words: of several questions, each with its name.
fn words_of(entry: &Value) -> Option<String> {
    let said = |a: &Value, most: usize| {
        let choices = a["choices"].as_array().into_iter().flatten();
        let said: Vec<&str> = [&a["choice"]]
            .into_iter()
            .chain(choices)
            .chain([&a["other"]])
            .filter_map(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect();
        let mut said = said.join(", ");
        if let Some((end, _)) = said.char_indices().nth(most) {
            said.truncate(end);
            said.push('…');
        }
        (!said.is_empty()).then_some(said)
    };
    match entry["answers"].as_array()?.as_slice() {
        [] => None,
        [one] => said(one, ANSWER_CHARS),
        several if several.iter().all(|a| a["skipped"] == true) => Some(ALL_LEFT.to_owned()),
        several => {
            let named = |a: &Value| {
                let said = said(a, ONE_ANSWER_CHARS).unwrap_or_else(|| "Skipped".to_owned());
                format!(
                    "{}: {said}",
                    a["header"].as_str().unwrap_or_default().trim()
                )
            };
            Some(several.iter().map(named).collect::<Vec<_>>().join(" · "))
        }
    }
}

const ANSWER_CHARS: usize = 300;
/// The same, of each of several.
const ONE_ANSWER_CHARS: usize = 150;

/// The harness's entry of a question of `session`. `None`: it is not the harness's, or it is gone.
async fn ask_entry(
    ctx: &Ctx,
    item: &str,
    session: &str,
    state: Option<&str>,
) -> Result<Option<Value>, Error> {
    let Some(question) = item
        .rsplit_once(":ask:")
        .and_then(|(_, rest)| rest.strip_prefix(session)?.strip_prefix(':'))
    else {
        return Ok(None);
    };
    let mut payload = json!({ "session_id": session, "limit": 200 });
    if let Some(state) = state {
        payload["state"] = json!(state);
    }
    let listed = ctx
        .iii
        .call(CallRequest {
            function_id: "harness::ask::list".into(),
            payload,
            action: None,
            timeout_ms: Some(5_000),
        })
        .await?;
    let entries = listed["entries"].as_array().into_iter().flatten();
    Ok(entries
        .into_iter()
        .find(|e| e["question_id"] == question)
        .cloned())
}

/// An item as the chat reads it.
struct ItemNow {
    kind: String,
    state: String,
    actions: String,
    subject: Option<String>,
    project: Option<String>,
    machine_wide: bool,
    external_id: String,
    resolved_by: Option<String>,
    resolved_at: i64,
}

fn item_row(ctx: &Ctx, item: &str) -> Option<ItemNow> {
    ctx.store
        .with_conn(|c| {
            c.query_row(
                &format!(
                    "SELECT COALESCE(t.kind, ''), COALESCE(t.state, ''), COALESCE(t.actions, '[]'), t.subject, a.project_id,
                        {MACHINE_WIDE}, COALESCE(a.external_id, ''), t.resolved_by, COALESCE(t.resolved_at, 0)
                     FROM attention t LEFT JOIN activities a ON a.id = t.activity_id WHERE t.id = ?1"
                ),
                [item],
                |r| {
                    Ok(ItemNow {
                        kind: r.get(0)?,
                        state: r.get(1)?,
                        actions: r.get(2)?,
                        subject: r.get(3)?,
                        project: r.get(4)?,
                        machine_wide: r.get(5)?,
                        external_id: r.get(6)?,
                        resolved_by: r.get(7)?,
                        resolved_at: r.get(8)?,
                    })
                },
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// `item {item_id}`: one approval or question as it stands, open or done.
async fn item_op(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let item = asked.request["item_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let Some(row) = item_row(ctx, &item) else {
        return Done::refused(item, "item_closed");
    };
    if !ANSWERED.contains(&row.kind.as_str()) {
        return Done::refused(item, "action_not_allowed");
    }
    if !in_shared(
        &shared(&ctx.store),
        row.project.as_deref(),
        row.machine_wide,
    ) {
        return Done::refused(item, "project_not_shared");
    }
    let body = if row.state == "open" {
        let conversation = Allowed {
            activity_id: String::new(),
            namespace: String::new(),
            provider: String::new(),
            external_id: row.external_id,
        };
        match item_body(
            ctx,
            &conversation,
            &item,
            &row.kind,
            row.subject.as_deref(),
            &row.actions,
        )
        .await
        {
            Some(mut body) => {
                body["state"] = json!("open");
                body
            }
            None => return Done::new(item, failed("item_unavailable")),
        }
    } else {
        closed_body(ctx, &item, &row).await
    };
    Done::new(item, ok()).with(json!({ "type": "item", "item": body }))
}

// --- respond ---------------------------------------------------------------------------------------

async fn respond(asked: &Asked<'_>) -> Done {
    let ctx = asked.ctx;
    let item = asked.request["item_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let action_id = asked.request["action_id"].as_str().unwrap_or_default();
    if asked.grants.remote_commands < Control::Respond {
        return Done::refused(item, "grant_off");
    }
    let found: Option<(String, String, Option<String>, bool)> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT COALESCE(t.kind, ''), COALESCE(t.state, ''), a.project_id,
                        EXISTS (SELECT 1 FROM chat_scopes s WHERE s.activity_id = COALESCE(a.root_id, a.id)
                                AND s.created_by = 'cloud' AND s.scope = 'shared')
                 FROM attention t LEFT JOIN activities a ON a.id = t.activity_id WHERE t.id = ?1",
                [&item],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
        })
        .ok()
        .flatten();
    let Some((kind, state, project, machine_wide)) = found else {
        return Done::refused(item, "item_closed");
    };
    if state != "open" {
        return Done::refused(item, "item_closed");
    }
    let permitted = match kind.as_str() {
        "approval" => matches!(action_id, "approve" | "deny"),
        "question" => matches!(action_id, "answer" | "dismiss"),
        "message" => matches!(
            action_id,
            "reply" | "draft" | "agent_reply" | "dismiss" | "move"
        ),
        _ => false,
    };
    if !permitted {
        return Done::refused(item, "action_not_allowed");
    }
    let in_shared = match &project {
        Some(p) => shared(&ctx.store).contains_key(p),
        None => machine_wide,
    };
    if !in_shared {
        return Done::refused(item, "project_not_shared");
    }
    let input = if action_id == "answer" {
        let Some(input) = answer_input(&asked.request["input"]) else {
            return Done::refused(item, "invalid_input");
        };
        Some(input)
    } else if kind == crate::messages::ITEM_KIND {
        let Some(input) = message_input(action_id, &asked.request["input"]) else {
            return Done::refused(item, "invalid_input");
        };
        input
    } else {
        None
    };
    let request = AttentionRespondRequest {
        item_id: item.clone(),
        action_id: action_id.to_owned(),
        input,
    };
    let by = authority(&asked.key.id, "respond");
    match crate::attention::respond_as(ctx, request, by, true).await {
        Ok(done) => match done["status"].as_str() {
            Some("refused") if done["reason"] == "not_open" => Done::refused(item, "item_closed"),
            _ if done["reason"] == channel::NO_ANSWER => Done::new(item, failed(UNSAID)),
            Some("refused" | "failed") => Done::refused(
                item,
                &code_of(done["reason"].as_str()).unwrap_or_else(|| "action_not_allowed".into()),
            ),
            _ => Done::new(item, ok()).with(json!({ "type": "ack" })),
        },
        Err(Error::Remote { code, .. }) if code == "not_open" || code == "not_found" => {
            Done::refused(item, "item_closed")
        }
        Err(Error::Remote { code, .. }) if code == channel::NO_ANSWER => {
            Done::new(item, failed(UNSAID))
        }
        Err(_) => Done::new(item, failed("failed")),
    }
}

/// What a message's action carries (A26): `reply` needs `{text}`, `agent_reply` may carry it, `move`
/// names `{project_id}` (null is none); the rest take nothing. `None` is an input that does not fit.
fn message_input(action_id: &str, input: &Value) -> Option<Option<Value>> {
    let text = input["text"].as_str().filter(|t| !t.trim().is_empty());
    match action_id {
        "reply" => text.map(|t| Some(json!({ "text": t }))),
        "agent_reply" => Some(text.map(|t| json!({ "text": t }))),
        "move" => match input {
            Value::Null => Some(Some(json!({ "project_id": null }))),
            Value::String(id) => Some(Some(json!({ "project_id": id }))),
            _ if input["project_id"].is_string() || input["project_id"].is_null() => {
                Some(Some(json!({ "project_id": input["project_id"] })))
            }
            _ => None,
        },
        _ => Some(None),
    }
}

/// What a question's answer carries to the provider: the chosen option, a list of them, or
/// the person's own words (`input = {option?, text?}`). Of several asked at once, one of those for each,
/// or null for one they leave to the agent (`{answers: [...]}`): one that says nothing leaves none.
fn answer_input(input: &Value) -> Option<Value> {
    if let Some(answers) = input["answers"].as_array() {
        let each = |one: &Value| match one {
            Value::Null => Some(Value::Null),
            one => one_answer(one),
        };
        let answers: Vec<Value> = answers.iter().map(each).collect::<Option<_>>()?;
        return Some(json!({ "answers": answers }));
    }
    one_answer(input)
}

fn one_answer(input: &Value) -> Option<Value> {
    let mut given: Vec<String> = match &input["option"] {
        Value::String(option) => vec![option.clone()],
        Value::Array(options) => options
            .iter()
            .filter_map(|o| o.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    if let Some(text) = input["text"].as_str() {
        given.push(text.to_owned());
    }
    given.retain(|g| !g.trim().is_empty());
    match given.len() {
        0 => None,
        1 => Some(json!(given[0])),
        _ => Some(json!(given)),
    }
}

// --- watching ---------------------------------------------------------------------------------------

/// The watches alive now, after the expired ones were dropped.
fn live_watches(ctx: &Ctx) -> i64 {
    let now = now_ms();
    ctx.store
        .with_conn(|c| {
            c.execute("DELETE FROM chat_watches WHERE expires_at < ?1", [now])?;
            c.query_row("SELECT COUNT(*) FROM chat_watches", [], |r| r.get(0))
        })
        .unwrap_or(0)
}

fn ensure_observer(ctx: &Ctx) {
    let mut observer = ctx.chat.observer.lock().unwrap_or_else(|e| e.into_inner());
    if observer.is_none() {
        *observer = Some(ctx.iii.observe(Source::function(MESSAGE_ADDED), WAKE));
    }
}

async fn drop_observer(ctx: &Ctx) {
    let handle = ctx
        .chat
        .observer
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(handle) = handle {
        let _ = handle.dispose().await;
    }
}

/// Seals frames for the browsers that watch a conversation, while one does. With nobody
/// watching nothing is observed, read, sealed or sent (D62), but for the end of an item that a browser still holds as
/// open.
pub async fn run(ctx: Arc<Ctx>) {
    close_key_items(&ctx).await;
    loop {
        if live_watches(&ctx) == 0 {
            drop_observer(&ctx).await;
            ctx.chat.wake.notified().await;
        } else {
            ensure_observer(&ctx);
            tokio::select! {
                () = ctx.chat.wake.notified() => {}
                () = tokio::time::sleep(POLL) => {}
            }
        }
        if live_watches(&ctx) > 0 {
            ensure_observer(&ctx);
            tick(&ctx).await;
        }
        ended(&ctx).await;
    }
}

/// How long an item that closed with nobody's name may still be signed: its worker says who answered on its own.
const SIGNED_WITHIN_MS: i64 = 60_000;

/// Tells each browser that holds an item as open that it is not, and what was decided. A browser keeps its frames and
/// iii cloud replays them, so without this the buttons come back (D-142).
async fn ended(ctx: &Arc<Ctx>) {
    if ctx.chat.told().is_empty() {
        return;
    }
    if !chat_on(&grants(&config::current(&ctx.policy))) {
        ctx.chat.told().clear();
        return;
    }
    if !ctx.iii.is_observed(FRAMES) {
        return;
    }
    let (Some(machine_id), Ok(keys)) = (
        ctx.store.setting(CLOUD_MACHINE).ok().flatten(),
        live_keys(&ctx.store),
    ) else {
        return;
    };
    let chosen = shared(&ctx.store);
    let mut told: Vec<((String, String), Told)> = ctx
        .chat
        .told()
        .iter()
        .map(|(pair, told)| (pair.clone(), told.clone()))
        .collect();
    told.sort_by(|a, b| a.0.1.cmp(&b.0.1));
    for held in told.chunk_by(|a, b| a.0.1 == b.0.1) {
        let item = held[0].0.1.as_str();
        let row = item_row(ctx, item)
            .filter(|row| in_shared(&chosen, row.project.as_deref(), row.machine_wide));
        let Some(row) = row else {
            ctx.chat.told().retain(|(_, held), _| held != item);
            continue;
        };
        if row.state == "open" {
            continue;
        }
        let by = signed(row.resolved_by.as_deref());
        // Who answered comes with the end of the answer, which wakes this again.
        if by.is_none() && ctx.answering.has(item) {
            continue;
        }
        let body = closed_body(ctx, item, &row).await;
        // Closed with nobody's name: its worker may still say who answered.
        let wait = by.is_none() && now_ms() - row.resolved_at < SIGNED_WITHIN_MS;
        for (pair, told) in held {
            let key = keys
                .iter()
                .find(|k| k.id == pair.0 && k.blocked_at.is_none());
            if let Some(key) = key
                && !(told.closed && by.is_none())
            {
                let mut frame = json!({ "type": "item", "item": body });
                if let Some(conversation) = &told.conversation {
                    frame["conversation"] = json!(conversation);
                }
                send_frames(ctx, seal_frames(ctx, &machine_id, key, None, vec![frame]));
            }
            let mut all = ctx.chat.told();
            match all.get_mut(pair) {
                Some(told) if key.is_some() && wait => told.closed = true,
                _ => drop(all.remove(pair)),
            }
        }
    }
}

struct Watch {
    key: Key,
    conversation: String,
    cursor: Option<String>,
}

fn watches(ctx: &Ctx) -> Vec<Watch> {
    ctx.store
        .with_conn(|c| {
            let mut statement = c.prepare(
                "SELECT k.id, k.public_key, w.conversation, w.cursor FROM chat_watches w
                 JOIN chat_keys k ON k.id = w.key_id
                 WHERE w.expires_at >= ?1 AND k.blocked_at IS NULL ORDER BY w.key_id, w.conversation",
            )?;
            statement
                .query_map([now_ms()], |r| {
                    Ok(Watch {
                        key: Key {
                            id: r.get(0)?,
                            public_key: r.get(1)?,
                            blocked_at: None,
                        },
                        conversation: r.get(2)?,
                        cursor: r.get(3)?,
                    })
                })?
                .collect()
        })
        .unwrap_or_default()
}

fn drop_watch(ctx: &Ctx, watch: &Watch) {
    let _ = ctx.store.with_conn(|c| {
        c.execute(
            "DELETE FROM chat_watches WHERE key_id = ?1 AND conversation = ?2",
            params![watch.key.id, watch.conversation],
        )
        .map(|_| ())
    });
}

/// One look at every watched conversation.
async fn tick(ctx: &Arc<Ctx>) {
    if !chat_on(&grants(&config::current(&ctx.policy))) {
        let _ = ctx
            .store
            .with_conn(|c| c.execute("DELETE FROM chat_watches", []).map(|_| ()));
        ctx.chat.sent().clear();
        ctx.chat.sent_messages().clear();
        return;
    }
    if !ctx.iii.is_observed(FRAMES) {
        return;
    }
    let Some(machine_id) = ctx.store.setting(CLOUD_MACHINE).ok().flatten() else {
        return;
    };
    let mut open_items: HashSet<(String, String)> = HashSet::new();
    let mut live: HashSet<(String, String)> = HashSet::new();
    for watch in watches(ctx) {
        live.insert((watch.key.id.clone(), watch.conversation.clone()));
        if watch.conversation == LIST_WATCH {
            watch_list(ctx, &machine_id, &watch);
            continue;
        }
        let Ok(conversation) = allowed(ctx, &watch.conversation) else {
            drop_watch(ctx, &watch);
            continue;
        };
        messages(ctx, &machine_id, &watch, &conversation).await;
        items(ctx, &machine_id, &watch, &conversation, &mut open_items).await;
    }
    ctx.chat.sent().retain(|pair| open_items.contains(pair));
    ctx.chat
        .sent_messages()
        .retain(|pair, _| live.contains(pair));
}

/// What is new in a watched conversation (§5.7.4). The functions a message calls run after the
/// agent wrote it, so the cursor stays before the last message while that one has calls: it is
/// read again at each look and sent again only when it says something else.
async fn messages(ctx: &Arc<Ctx>, machine_id: &str, watch: &Watch, conversation: &Allowed) {
    let pair = (watch.key.id.clone(), watch.conversation.clone());
    let mut cursor = watch.cursor.clone();
    for _ in 0..4 {
        let Ok((page, next)) = transcript(ctx, conversation, cursor.as_deref(), PAGE).await else {
            return;
        };
        let Some(last) = page.last() else {
            return;
        };
        let count = page.len();
        let last_id = last["id"].as_str().map(str::to_owned);
        let running =
            last["role"] == "agent" && last["calls"].as_array().is_some_and(|c| !c.is_empty());
        let keep = if running {
            before_last(ctx, conversation, cursor.as_deref(), count).await
        } else {
            next.clone()
        };
        let digests: Sent = page
            .iter()
            .filter_map(|m| Some((m["id"].as_str()?.to_owned(), digest(m))))
            .collect();
        let sent = ctx
            .chat
            .sent_messages()
            .get(&pair)
            .cloned()
            .unwrap_or_default();
        let fresh: Vec<Value> = page
            .into_iter()
            .filter(|m| {
                m["id"]
                    .as_str()
                    .is_none_or(|id| sent.get(id) != digests.get(id))
            })
            .collect();
        let nothing = fresh.is_empty();
        if !nothing {
            let bodies = messages_frames(&watch.conversation, fresh, keep.as_deref());
            let frames = seal_frames(ctx, machine_id, &watch.key, None, bodies);
            if frames.is_empty() {
                return;
            }
            send_frames(ctx, frames);
        }
        ctx.chat.sent_messages().insert(pair.clone(), digests);
        if keep != watch.cursor {
            let _ = ctx.store.with_conn(|c| {
                c.execute(
                    "UPDATE chat_watches SET cursor = ?3 WHERE key_id = ?1 AND conversation = ?2",
                    params![watch.key.id, watch.conversation, keep],
                )
                .map(|_| ())
            });
        }
        // Entries that are no message can fill the page after the one that waits: look past them.
        if running && nothing && next.is_some() && next != last_id {
            cursor = next;
        } else if count < PAGE as usize {
            return;
        } else {
            cursor = keep;
        }
    }
}

/// The cursor before the last of the `count` messages after `after`. A cursor is the provider's
/// own, so it is asked for: one message less.
async fn before_last(
    ctx: &Ctx,
    conversation: &Allowed,
    after: Option<&str>,
    count: usize,
) -> Option<String> {
    let stay = after.map(str::to_owned);
    if count < 2 {
        return stay;
    }
    match transcript(ctx, conversation, after, count as u32 - 1).await {
        Ok((page, cursor)) if page.len() < count => cursor.or(stay),
        _ => stay,
    }
}

fn digest(message: &Value) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    message.to_string().hash(&mut hasher);
    hasher.finish()
}

/// The list of conversations, sent when it differs from what this browser last got. The cursor
/// of the watch keeps only a digest of it.
fn watch_list(ctx: &Arc<Ctx>, machine_id: &str, watch: &Watch) {
    use sha2::{Digest, Sha256};
    let listed = list_conversations(ctx);
    let digest: String = Sha256::digest(json!(listed).to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if watch.cursor.as_deref() == Some(digest.as_str()) {
        return;
    }
    let body = json!({ "type": "conversations", "conversations": listed });
    let frames = seal_frames(ctx, machine_id, &watch.key, None, vec![body]);
    if frames.is_empty() {
        return;
    }
    send_frames(ctx, frames);
    let _ = ctx.store.with_conn(|c| {
        c.execute(
            "UPDATE chat_watches SET cursor = ?3 WHERE key_id = ?1 AND conversation = ?2",
            params![watch.key.id, watch.conversation, digest],
        )
        .map(|_| ())
    });
}

type ItemRow = (String, String, Option<String>, String);

/// The open approvals and questions of a conversation, in the projects shared now. A
/// conversation iii cloud opened for the whole machine has no project of its own: its own items
/// are listed too.
fn open_items_of(
    ctx: &Ctx,
    conversation: &Allowed,
    chosen: &BTreeMap<String, SharedProject>,
) -> Vec<ItemRow> {
    let all: Vec<(ItemRow, Option<String>, bool)> = ctx
        .store
        .with_conn(|c| {
            let mut statement = c.prepare(
                "SELECT t.id, t.kind, t.subject, COALESCE(t.actions, '[]'), a.project_id,
                        EXISTS (SELECT 1 FROM chat_scopes s WHERE s.activity_id = COALESCE(a.root_id, a.id)
                                AND s.created_by = 'cloud' AND s.scope = 'shared')
                 FROM attention t JOIN activities a ON a.id = t.activity_id
                 WHERE t.state = 'open' AND t.kind IN ('approval', 'question', 'message')
                   AND (a.id = ?1 OR a.root_id = ?1) ORDER BY t.created_at, t.id",
            )?;
            statement
                .query_map([&conversation.activity_id], |r| {
                    Ok((
                        (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?),
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?
                .collect()
        })
        .unwrap_or_default();
    all.into_iter()
        .filter(|(_, project, machine_wide)| match project {
            Some(p) => chosen.contains_key(p),
            None => *machine_wide,
        })
        .map(|(row, ..)| row)
        .collect()
}

/// The open approvals and questions of a watched conversation, once each per browser (§3.8).
async fn items(
    ctx: &Arc<Ctx>,
    machine_id: &str,
    watch: &Watch,
    conversation: &Allowed,
    open_items: &mut HashSet<(String, String)>,
) {
    let chosen = shared(&ctx.store);
    for (id, kind, subject, actions) in open_items_of(ctx, conversation, &chosen) {
        let pair = (watch.key.id.clone(), id.clone());
        open_items.insert(pair.clone());
        if ctx.chat.sent().contains(&pair) {
            continue;
        }
        let Some(mut item) =
            item_body(ctx, conversation, &id, &kind, subject.as_deref(), &actions).await
        else {
            continue;
        };
        item["state"] = json!("open");
        let body = json!({ "type": "item", "conversation": watch.conversation, "item": item });
        let frames = seal_frames(ctx, machine_id, &watch.key, None, vec![body]);
        if !frames.is_empty() {
            let told = Told {
                conversation: Some(watch.conversation.clone()),
                closed: false,
            };
            ctx.chat.told().insert(pair.clone(), told);
            ctx.chat.sent().insert(pair);
            send_frames(ctx, frames);
        }
    }
}

/// The `item` of a frame: what the approval gate already redacted, or the question as the
/// harness holds it. `None` while it cannot be told yet.
async fn item_body(
    ctx: &Ctx,
    conversation: &Allowed,
    id: &str,
    kind: &str,
    subject: Option<&str>,
    actions: &str,
) -> Option<Value> {
    if kind == crate::messages::ITEM_KIND {
        return crate::messages::thread::item_frame(ctx, id, actions, FRAME_BUDGET);
    }
    if kind == "approval" {
        let function_id = subject
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .filter(|s| s["type"] == "function_id")
            .and_then(|s| s["value"].as_str().map(str::to_owned));
        let mut item = json!({ "item_id": id, "kind": "approval" });
        if let Some(function_id) = function_id {
            item["function_id"] = json!(function_id);
        }
        if let Some(held) = crate::attention::held(ctx, id).await {
            if let Some(arguments) = held.arguments {
                item["arguments_excerpt"] = json!(arguments);
            }
            if item["function_id"].is_null()
                && let Some(function_id) = held.function_id
            {
                item["function_id"] = json!(function_id);
            }
        }
        // As the sealed names say it. They go by project, and an agent of the machine itself is of none.
        if let Some((words, cut)) = approval_words(ctx, id) {
            item["words"] = json!(words);
            if cut {
                item["cut"] = json!(true);
            }
        }
        return Some(item);
    }
    // A question that has no `answer` action is answered on the machine.
    let actions: Value = serde_json::from_str(actions).unwrap_or_default();
    let answer = actions.as_array()?.iter().find(|a| a["id"] == "answer")?;
    if answer["input"]["type"] == asked::SEVERAL {
        return several(ctx, id, &actions);
    }
    let entry = ask_entry(ctx, id, &conversation.external_id, Some("open")).await;
    let entry = entry.ok().flatten()?;
    let question = entry["questions"].as_array()?.first()?;
    Some(json!({
        "item_id": id, "kind": "question",
        "question": {
            "text": question["question"].as_str()?,
            "options": question["options"].as_array().into_iter().flatten()
                .filter_map(|o| o["label"].as_str()).collect::<Vec<_>>(),
            "multiple": question["multi_select"].as_bool().unwrap_or(false),
        }
    }))
}

/// Several questions asked at once, as the names tell them. `question` says how many there are, for a browser that
/// does not know `questions`: the first of them alone would be read as the only one.
fn several(ctx: &Ctx, id: &str, actions: &Value) -> Option<Value> {
    let (_, _, description) = said_of(ctx, id)?;
    let mut question = asked::question(&description, actions)?;
    let questions = std::mem::take(&mut question.questions);
    let mut item = json!({ "item_id": id, "kind": "question", "question": question });
    if !questions.is_empty() {
        item["questions"] = json!(questions);
    }
    Some(item)
}

/// What an open approval does, in one line, and whether what runs has more to it.
fn approval_words(ctx: &Ctx, id: &str) -> Option<(String, bool)> {
    let (subject, title, description) = said_of(ctx, id)?;
    let subject = serde_json::from_str(&subject).unwrap_or_default();
    crate::attention::words_of(&subject, &title, &description)
}

/// The subject, the title and the description of an item.
fn said_of(ctx: &Ctx, id: &str) -> Option<(String, String, String)> {
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "SELECT COALESCE(subject, 'null'), COALESCE(title, ''), COALESCE(description, '')
                 FROM attention WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// What the observer of `session::on-message-added` hands over: only that it fired matters.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct MessageAdded {}

/// The notification's answer: nothing.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Notified {}

/// `control-plane::federation::chat_keys`, `control-plane::on-chat-frames` and the private
/// target of the observer that notifies the watcher.
pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register_async(
        iii,
        ctx,
        "federation::chat_keys",
        "The browsers whose keys may read the chat through iii cloud (the whole list). Only the iii-cloud worker.",
        |ctx, request: ChatKeysRequest| async move { apply_keys(&ctx, request).await },
    );
    event::<ChatFramesEvent>(
        iii,
        "on-chat-frames",
        "Frames of the chat sealed for one browser each (ciphertext only).",
    );
    let wake = ctx.clone();
    iii.register_function(
        WAKE,
        RegisterFunction::new(move |_: MessageAdded| {
            wake.chat.wake();
            Ok::<_, Error>(Notified {})
        })
        .description("A message was added to a session someone watches.")
        .private(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_the_option_the_options_or_the_words() {
        assert_eq!(
            answer_input(&json!({ "option": "Yes" })),
            Some(json!("Yes"))
        );
        assert_eq!(
            answer_input(&json!({ "option": ["A", "B"] })),
            Some(json!(["A", "B"]))
        );
        assert_eq!(
            answer_input(&json!({ "text": "my own" })),
            Some(json!("my own"))
        );
        assert_eq!(
            answer_input(&json!({ "option": "A", "text": "and more" })),
            Some(json!(["A", "and more"]))
        );
        assert_eq!(answer_input(&json!({ "text": "  " })), None);
        assert_eq!(answer_input(&json!({})), None);
    }

    #[test]
    fn several_answers_go_together_in_their_order() {
        assert_eq!(
            answer_input(&json!({ "answers": [
                { "option": "Add /health" }, null, { "option": ["production", "staging"] },
                { "text": "Add a health check" }, { "option": ["staging"], "text": "and the demo" },
            ] })),
            Some(json!({ "answers": [
                "Add /health", null, ["production", "staging"], "Add a health check", ["staging", "and the demo"],
            ] }))
        );
        // Every one of them may be left to the agent.
        let left = json!({ "answers": [null, null] });
        assert_eq!(answer_input(&left), Some(left.clone()));
        // One that says nothing is not one the person left to the agent.
        for blank in [
            json!({}),
            json!({ "text": " " }),
            json!({ "option": [] }),
            json!("Yes"),
        ] {
            let input = json!({ "answers": [{ "option": "Yes" }, blank] });
            assert_eq!(answer_input(&input), None, "{input}");
        }
    }

    #[test]
    fn the_answer_to_several_questions_names_each() {
        let words = |answers: Value| words_of(&json!({ "answers": answers }));
        assert_eq!(
            words(json!([
                { "header": "Health route", "choice": "Add /health" },
                { "header": "Lock file", "skipped": true },
                { "header": "Environments", "choices": ["production", "staging"], "other": "the demo" },
                { "header": "PR title", "other": "Add a health check" },
            ]))
            .as_deref(),
            Some("Health route: Add /health · Lock file: Skipped · Environments: production, staging, the demo · PR title: Add a health check")
        );
        // Every one of them left to the agent.
        let left = |header: &str| json!({ "header": header, "skipped": true });
        assert_eq!(
            words(json!([left("Health route"), left("Lock file")])).as_deref(),
            Some("Left to the agent")
        );
        // A long one leaves room to the others.
        let long = words(
            json!([{ "header": "A", "other": "x".repeat(400) }, { "header": "B", "choice": "Yes" }]),
        );
        assert_eq!(long.unwrap(), format!("A: {}… · B: Yes", "x".repeat(150)));
        // One alone has no name, as before.
        assert_eq!(
            words(json!([{ "header": "A", "choice": "Yes" }])).as_deref(),
            Some("Yes")
        );
        assert_eq!(words(json!([{ "header": "A", "skipped": true }])), None);
        assert_eq!(words(json!([])), None);
        let long = words(json!([{ "header": "A", "other": "x".repeat(400) }]));
        assert_eq!(long.unwrap(), format!("{}…", "x".repeat(300)));
    }

    #[test]
    fn a_closed_item_says_where_it_was_answered() {
        let by = |origin: &str, kind: &str, actor: &str| {
            json!({ "origin": origin, "actor": { "type": kind, "id": actor } }).to_string()
        };
        let said = |by: &str| signed(Some(by)).map(|by| resolved_in(&by));
        for (origin, actor, words) in [
            ("local", "local", "Answered on the machine"),
            ("cloud", "k", "Answered in iii cloud"),
            ("channel", "slack", "Answered in Slack"),
        ] {
            assert_eq!(said(&by(origin, "user", actor)).as_deref(), Some(words));
        }
        // What only expired, or closed on its own, nobody answered.
        assert_eq!(said(&by("local", "system", "control-plane")), None);
        assert_eq!(said(r#"{"type":"system","reason":"activity_ended"}"#), None);
        assert_eq!(signed(None), None);
    }

    #[test]
    fn a_provider_reason_leaves_only_as_a_code() {
        assert_eq!(code_of(Some("not_running")).as_deref(), Some("not_running"));
        assert_eq!(code_of(Some("it said SENTINEL words")), None);
        assert_eq!(code_of(Some("")), None);
        assert_eq!(code_of(None), None);
    }

    #[test]
    fn messages_are_cut_into_frames_that_fit_and_the_cursor_ends_the_last() {
        let long = "é".repeat(MAX_MESSAGE_TEXT);
        let messages: Vec<Value> = (0..6)
            .map(|i| json!({ "id": format!("m{i}"), "role": "agent", "text": long, "at": i }))
            .collect();
        let frames = messages_frames("act", messages, Some("c9"));
        assert!(frames.len() > 1);
        for (i, frame) in frames.iter().enumerate() {
            assert!(frame.to_string().len() <= seal::MAX_INPUT, "{i}");
            assert_eq!(frame["cursor"].is_string(), i == frames.len() - 1);
            for message in frame["messages"].as_array().unwrap() {
                assert!(message["text"].as_str().unwrap().len() <= MAX_MESSAGE_TEXT);
            }
        }
        let none = messages_frames("act", Vec::new(), None);
        assert_eq!(none.len(), 1);
        assert_eq!(none[0]["messages"], json!([]));
    }

    /// R36: `told` went whole, and a frame over the ceiling is not sealed: every message in it was lost.
    #[test]
    fn what_the_agent_read_is_cut_as_the_text_is_and_keeps_the_line_of_its_fix() {
        let line = "iii-cloud hand-off 6dcf1a2b\n";
        let long = format!("{line}{}", "{\"a\": \"b\"}\n".repeat(20_000));
        let short = format!("{line}Fix #4 in production.");
        let note = |id: &str, text: &str, told: &str| json!({ "id": id, "role": "system", "text": text, "told": told, "at": 1 });
        let typed = json!({ "id": "m3", "role": "person", "text": "Fix it", "at": 2 });
        let messages = vec![
            note("m1", &long, &long),
            note("m2", "It told your agent.", &short),
            typed.clone(),
        ];
        let frames = messages_frames("act", messages, None);
        assert!(
            frames
                .iter()
                .all(|f| f.to_string().len() <= seal::MAX_INPUT)
        );
        let sent: Vec<&Value> = frames
            .iter()
            .flat_map(|f| f["messages"].as_array().unwrap())
            .collect();
        let told = sent[0]["told"].as_str().unwrap();
        assert!(told.starts_with(line) && long.starts_with(told));
        // Its end and no more of it: with the quotes and the lines, it takes all it may.
        let takes = json!(told).to_string().len() - 2;
        assert!(
            (MAX_MESSAGE_TEXT - 2..=MAX_MESSAGE_TEXT).contains(&takes),
            "{takes}"
        );
        assert_eq!(sent[0]["text"], sent[0]["told"]);
        assert_eq!(sent[1]["told"], short.as_str());
        assert_eq!(sent[2], &typed, "and nothing is put where there is none");
    }

    #[test]
    fn names_are_cut_into_frames_that_fit_and_there_is_always_one() {
        assert_eq!(
            names_frames(BTreeMap::new()),
            vec![json!({ "type": "names", "names": {} })]
        );
        let name = "\u{1F680}".repeat(120);
        let all: BTreeMap<String, String> = (0..MAX_NAMES)
            .map(|i| {
                (
                    format!("default:harness:agent.session:{i:03}"),
                    name.clone(),
                )
            })
            .collect();
        let frames = names_frames(all.clone());
        assert!(frames.len() > 1);
        let mut told = BTreeMap::new();
        for frame in &frames {
            assert!(frame.to_string().len() < FRAME_BUDGET + 1024);
            for (id, name) in frame["names"].as_object().unwrap() {
                told.insert(id.clone(), name.as_str().unwrap().to_owned());
            }
        }
        assert_eq!(told, all);
    }

    #[test]
    fn labels_and_ids_of_keys_are_cleaned() {
        assert_eq!(
            clean_label(Some("  Chrome\n on Mac ")).as_deref(),
            Some("Chrome on Mac")
        );
        assert_eq!(clean_label(Some("   ")), None);
        assert_eq!(
            clean_label(Some(&"x".repeat(100))).map(|l| l.len()),
            Some(64)
        );
        assert!(valid_key_id("0b6c2a9e-4f1d"));
        assert!(!valid_key_id(""));
        assert!(!valid_key_id("a b"));
        assert!(!valid_key_id("a:b"));
    }
}
