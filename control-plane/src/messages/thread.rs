//! The thread: its rows, its activity, its item and what it says of itself.

use std::sync::Arc;

use iii_activity::channel::{InboundMessage, ReceivedResponse};
use iii_activity::{
    ActivityRecord, AttentionAction, AttentionInput, AttentionSeverity, Authority, EventOp,
    KindManifest, ObservedState, ProviderEvent, ProviderManifest, now_ms,
};
use iii_sdk::Error;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{ITEM_KIND, KIND, PROVIDER, QUIET_MS, cut, first_line};
use crate::authority::Scope;
use crate::channels::Found;
use crate::ctx::Ctx;
use crate::functions::remote;
use crate::ingest;
use crate::store::rows;

/// A conversation of a channel, as the store keeps it.
#[derive(Debug, Clone)]
pub struct Thread {
    pub id: String,
    pub channel: String,
    pub channel_label: String,
    pub account: Option<String>,
    pub thread_ref: String,
    pub project_id: Option<String>,
    /// `{by, ref?, before?}`, once the project was decided (even to none). `before` is
    /// `{project_id, since}`: the project the wait that began at message `since` was about, when a
    /// later message of it took the conversation to another.
    pub linked_by: Option<Value>,
    pub why: Option<String>,
    pub place: Option<Value>,
    pub sender_label: String,
    pub context: Option<Value>,
    pub brief: Option<Value>,
    pub brief_state: Option<String>,
    pub brief_session: Option<String>,
    pub brief_turn: Option<String>,
    pub draft: Option<String>,
    pub draft_state: Option<String>,
    pub draft_turn: Option<String>,
    pub draft_mode: Option<String>,
    pub draft_by: Option<String>,
    pub opened_at: i64,
    pub last_at: i64,
    pub sends_as: Option<String>,
}

const COLUMNS: &str = "id, channel, channel_label, account, thread_ref, project_id, linked_by, why, place,
    sender_label, context, brief, brief_state, brief_session, brief_turn, draft, draft_state, draft_turn,
    draft_mode, draft_by, opened_at, last_at, sends_as";

fn parse(text: Option<String>) -> Option<Value> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

/// The stored brief: `{wants, matters, reply, facts, risk}`. One from before
/// 5.6 was `{text, facts}`, a paragraph, which stands for what the person
/// wants; those leave with their text, 30 days after the thread ends.
fn brief_of(stored: Value) -> Value {
    match stored.get("text") {
        Some(text) => json!({
            "wants": text, "matters": null, "reply": null, "facts": stored["facts"], "risk": null,
        }),
        None => stored,
    }
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Thread> {
    Ok(Thread {
        id: r.get(0)?,
        channel: r.get(1)?,
        channel_label: r.get(2)?,
        account: r.get(3)?,
        thread_ref: r.get(4)?,
        project_id: r.get(5)?,
        linked_by: parse(r.get(6)?),
        why: r.get(7)?,
        place: parse(r.get(8)?),
        sender_label: r.get(9)?,
        context: parse(r.get(10)?),
        brief: parse(r.get(11)?).map(brief_of),
        brief_state: r.get(12)?,
        brief_session: r.get(13)?,
        brief_turn: r.get(14)?,
        draft: r.get(15)?,
        draft_state: r.get(16)?,
        draft_turn: r.get(17)?,
        draft_mode: r.get(18)?,
        draft_by: r.get(19)?,
        opened_at: r.get(20)?,
        last_at: r.get(21)?,
        sends_as: r.get(22)?,
    })
}

pub fn get(ctx: &Ctx, id: &str) -> Option<Thread> {
    ctx.store.with_conn(|c| get_in(c, id)).ok().flatten()
}

pub fn get_in(conn: &Connection, id: &str) -> rusqlite::Result<Option<Thread>> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM message_threads WHERE id = ?1"),
        [id],
        row,
    )
    .optional()
}

/// The thread whose harness session is `session`.
pub fn by_session(ctx: &Ctx, session: &str) -> Option<Thread> {
    ctx.store
        .with_conn(|c| {
            c.query_row(
                &format!("SELECT {COLUMNS} FROM message_threads WHERE brief_session = ?1"),
                [session],
                row,
            )
            .optional()
        })
        .ok()
        .flatten()
}

pub fn id_of_external(ctx: &Ctx, external_id: &str) -> Option<String> {
    Some(activity_id_of(external_id)).filter(|id| get(ctx, id).is_some())
}

/// The thread's `external_id`: the channel and 16 hex characters of the SHA-256
/// of its `thread_ref`, so the activity names nothing of the conversation.
pub fn external_id(channel: &str, thread_ref: &str) -> String {
    format!("{channel}:{}", hash16(thread_ref))
}

/// 16 hex characters of the SHA-256 of `text`.
pub fn hash16(text: &str) -> String {
    Sha256::digest(text.as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn activity_id_of(external_id: &str) -> String {
    iii_activity::activity_id("default", PROVIDER, KIND, external_id)
}

// --- the provider ------------------------------------------------------------------------------------

pub fn manifest() -> ProviderManifest {
    let mut manifest = ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION"))
        .kind(KindManifest::new(KIND, "Message"));
    manifest.message = Some("control-plane::messages::send".into());
    manifest.transcript = Some("control-plane::messages::thread".into());
    manifest
}

/// Registers the provider's row (idempotent) for this run.
pub fn register_provider(ctx: &Ctx) {
    let manifest = serde_json::to_value(manifest()).unwrap_or(Value::Null);
    let _ = ctx.store.with_tx(|conn| {
        let mut rec = rows::provider_get(conn, "default", PROVIDER)?
            .unwrap_or_else(|| ingest::provider_rec("default", PROVIDER, None, manifest.clone()));
        rec.manifest = Some(manifest.clone());
        rec.status = "connected".into();
        rec.instance_id = ctx.messages.instance_id.clone();
        rec.instance_started_at = ctx.messages.started_at;
        rec.last_seq = 0;
        rec.error = None;
        rows::provider_put(conn, &rec)
    });
}

/// "Bob · Slack DM": who, and where, in the person's words. Local only.
pub fn title(thread: &Thread) -> String {
    let kind = thread.place.as_ref().and_then(|p| p["kind"].as_str());
    let label = thread
        .place
        .as_ref()
        .and_then(|p| p["label"].as_str())
        .filter(|l| !l.is_empty());
    let where_ = match (kind, label) {
        (Some("dm"), _) => " DM".to_owned(),
        (Some("group" | "channel"), Some(label)) => format!(" {label}"),
        (Some("group"), None) => " group".to_owned(),
        (Some("channel"), None) => " channel".to_owned(),
        _ => String::new(),
    };
    let who = if thread.sender_label.is_empty() {
        "Someone"
    } else {
        &thread.sender_label
    };
    format!("{who} · {}{where_}", thread.channel_label)
}

/// The id of the open item of a thread, and the seq it was raised at.
pub fn open_item(conn: &Connection, thread_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM attention WHERE activity_id = ?1 AND source = 'control-plane' AND kind = ?2
           AND state = 'open'",
        params![thread_id, ITEM_KIND],
        |r| r.get(0),
    )
    .optional()
}

/// The first message of the thread nobody answered or dismissed yet, if any.
pub fn first_unanswered(conn: &Connection, thread_id: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT MIN(seq) FROM messages WHERE thread_id = ?1 AND role = 'contact'
           AND seq > MAX(COALESCE((SELECT MAX(seq) FROM messages WHERE thread_id = ?1 AND role != 'contact'), 0),
                         COALESCE((SELECT handled_seq FROM message_threads WHERE id = ?1), 0))",
        [thread_id],
        |r| r.get(0),
    )
}

/// Writes the thread's activity from its rows: waiting while an item is open,
/// completed (answered, or dismissed) while none is, until the next message. A
/// conversation is never work in progress. One writer, so the record's revision
/// is the provider's next number.
pub async fn publish(ctx: &Arc<Ctx>, id: &str) {
    let Some(thread) = get(ctx, id) else { return };
    let (waiting, last_role, handled_at): (bool, Option<String>, Option<i64>) = ctx
        .store
        .with_conn(|c| {
            let waiting = open_item(c, id)?.is_some();
            let last: Option<String> = c
                .query_row(
                    "SELECT role FROM messages WHERE thread_id = ?1 ORDER BY seq DESC LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            // When its last item was closed, or the last word if that came later.
            let handled = c.query_row(
                "SELECT MAX(at) FROM (
                     SELECT resolved_at AS at FROM attention WHERE activity_id = ?1 AND kind = ?2
                     UNION ALL SELECT at FROM messages WHERE thread_id = ?1)",
                params![id, ITEM_KIND],
                |r| r.get(0),
            )?;
            Ok((waiting, last, handled))
        })
        .unwrap_or((false, None, None));
    let (state, reason) = if waiting {
        (ObservedState::Waiting, "unanswered")
    } else if last_role.as_deref() == Some("contact") || last_role.is_none() {
        (ObservedState::Completed, "dismissed")
    } else {
        (ObservedState::Completed, "answered")
    };
    let external = external_id(&thread.channel, &thread.thread_ref);
    let mut record = ActivityRecord::new("default", PROVIDER, KIND, &external, title(&thread));
    record.label = "Message".into();
    record.capabilities = vec!["inspect".into(), "message".into()];
    record.observed_state = state;
    record.reason = Some(reason.into());
    record.created_at = thread.opened_at;
    record.started_at = Some(thread.opened_at);
    record.finished_at = if waiting {
        None
    } else {
        handled_at.or(Some(thread.last_at))
    };
    record.context.project_id = thread.project_id.clone();
    record.context.started_from = Some(thread.channel.clone());
    record.context.started_from_ref = Some(thread.thread_ref.clone());
    let seq = ctx.messages.next_seq();
    record.revision = seq;
    record.instance_id = ctx.messages.instance_id.clone();
    let event = ProviderEvent {
        instance_id: ctx.messages.instance_id.clone(),
        instance_started_at: ctx.messages.started_at,
        seq,
        at: now_ms(),
        op: EventOp::Upsert,
        activity: Some(record),
        activity_id: None,
        attention: None,
        attention_id: None,
    };
    if let Ok(applied) = ingest::apply_event(&ctx.store, "default", PROVIDER, &event, now_ms()) {
        ctx.send(applied.emits).await;
    }
    // A browser that watches the thread reads what changed.
    ctx.chat.wake();
}

// --- receiving ---------------------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn add_message(
    conn: &Connection,
    thread_id: &str,
    message_ref: Option<&str>,
    from: (&str, &str),
    role: &str,
    text: &str,
    attachments: Option<&Value>,
    at: i64,
    by: Option<&str>,
) -> rusqlite::Result<Option<i64>> {
    let seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE thread_id = ?1",
        [thread_id],
        |r| r.get(0),
    )?;
    let added = conn.execute(
        "INSERT OR IGNORE INTO messages (thread_id, seq, message_ref, from_id, from_label, role, text, attachments, at, by)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            thread_id,
            seq,
            message_ref,
            from.0,
            from.1,
            role,
            text,
            attachments.map(Value::to_string),
            at,
            by
        ],
    )?;
    Ok((added == 1).then_some(seq))
}

/// Adds a message the person or their agent sent from here.
pub fn add_sent(
    ctx: &Ctx,
    thread_id: &str,
    message_ref: &str,
    role: &str,
    text: &str,
    at: i64,
    by: &str,
) {
    let _ = ctx.store.with_conn(|c| {
        add_message(
            c,
            thread_id,
            Some(message_ref),
            ("", ""),
            role,
            text,
            None,
            at,
            Some(by),
        )
        .map(|_| ())
    });
}

fn attachments_of(message: &InboundMessage) -> Option<Value> {
    (!message.attachments.is_empty()).then(|| json!(message.attachments))
}

/// One message from a channel's worker (4.2.1), after the checks: finds or
/// opens the thread, keeps the message and the item.
pub async fn receive(
    ctx: &Arc<Ctx>,
    found: &Found,
    mut message: InboundMessage,
) -> Result<ReceivedResponse, Error> {
    message.text = cut(&message.text, iii_activity::channel::MAX_INBOUND_TEXT).to_owned();
    let channel = message.channel.clone();
    let existing: Option<Thread> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                &format!(
                    "SELECT {COLUMNS} FROM message_threads WHERE channel = ?1 AND thread_ref = ?2"
                ),
                params![channel, message.thread_ref],
                row,
            )
            .optional()
        })
        .map_err(super::db_err)?;
    // The person's own answer closes what waits; it never opens a thread.
    if message.from.me && existing.is_none() {
        return Ok(ReceivedResponse {
            accepted: false,
            thread_id: None,
        });
    }
    // The rules of 4.2.4 until the project is decided; then it goes to the one a message names.
    let decided = match existing.as_ref().filter(|t| t.linked_by.is_some()) {
        Some(thread) => super::link::follow(ctx, thread.project_id.as_deref(), &message.text).await,
        None => super::link::find(ctx, &message).await,
    };
    let id = existing
        .as_ref()
        .map(|t| t.id.clone())
        .unwrap_or_else(|| activity_id_of(&external_id(&channel, &message.thread_ref)));
    let now = now_ms();
    let place = message.place.as_ref().map(|p| json!(p));
    let why = message.why.map(|w| crate::ingest::enum_str(&w));
    let role = if message.from.me { "person" } else { "contact" };
    let by_channel = message.from.me.then_some("channel");
    let sends_as = found
        .manifest
        .inbound
        .as_ref()
        .map(|i| crate::ingest::enum_str(&i.sends_as));
    let outcome = ctx
        .store
        .with_tx(|conn| {
            if existing.is_none() {
                conn.execute(
                    "INSERT INTO message_threads (id, channel, channel_label, account, thread_ref, why, place,
                        sender_label, opened_at, last_at, sends_as) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,?10)",
                    params![
                        id,
                        channel,
                        found.manifest.label,
                        message.account,
                        message.thread_ref,
                        why,
                        place.as_ref().map(Value::to_string),
                        message.from.label,
                        now,
                        sends_as
                    ],
                )?;
                for earlier in message
                    .earlier
                    .iter()
                    .take(iii_activity::channel::MAX_EARLIER)
                {
                    let role = if earlier.from.me { "person" } else { "contact" };
                    add_message(
                        conn,
                        &id,
                        Some(&earlier.message_ref),
                        (&earlier.from.id, &earlier.from.label),
                        role,
                        cut(&earlier.text, iii_activity::channel::MAX_INBOUND_TEXT),
                        None,
                        earlier.at,
                        earlier.from.me.then_some("channel"),
                    )?;
                }
            }
            let seq = add_message(
                conn,
                &id,
                Some(&message.message_ref),
                (&message.from.id, &message.from.label),
                role,
                &message.text,
                attachments_of(&message).as_ref(),
                message.at,
                by_channel,
            )?;
            if seq.is_none() {
                // The worker said it twice.
                return Ok(None);
            }
            conn.execute(
                "UPDATE message_threads SET last_at = ?2, ended_at = NULL,
                    sender_label = CASE WHEN ?3 THEN sender_label ELSE ?4 END,
                    why = COALESCE(?5, why), place = COALESCE(?6, place), sends_as = COALESCE(?7, sends_as)
                 WHERE id = ?1",
                params![
                    id,
                    now,
                    message.from.me,
                    message.from.label,
                    why,
                    place.as_ref().map(Value::to_string),
                    sends_as
                ],
            )?;
            if let Some(linked) = &decided {
                let mut how = linked.how.clone();
                // What was asked before still waits, about the project of before.
                let since = first_unanswered(conn, &id)?.filter(|since| Some(*since) != seq);
                if let (Some(thread), Some(since)) = (&existing, since) {
                    how["before"] = match thread.linked_by.as_ref().map(|l| &l["before"]) {
                        Some(before) if before["since"] == json!(since) => before.clone(),
                        _ => json!({ "project_id": thread.project_id, "since": since }),
                    };
                }
                conn.execute(
                    "UPDATE message_threads SET project_id = ?2, linked_by = ?3 WHERE id = ?1",
                    params![id, linked.project_id, how.to_string()],
                )?;
            }
            Ok(seq)
        })
        .map_err(super::db_err)?;
    if outcome.is_none() {
        return Ok(ReceivedResponse {
            accepted: true,
            thread_id: Some(id),
        });
    }
    if message.from.me {
        // Answered in the channel itself.
        let by = super::in_channel(&channel, &message.from.label);
        super::brief::spend_draft(ctx, &id);
        close_item(ctx, &id, &by, "resolved").await;
    } else {
        if let Some(thread) = get(ctx, &id) {
            super::brief::message_came(ctx, thread);
        }
        raise_or_touch(ctx, &id).await;
    }
    publish(ctx, &id).await;
    if !message.from.me {
        super::brief::schedule(ctx, &id);
    }
    Ok(ReceivedResponse {
        accepted: true,
        thread_id: Some(id),
    })
}

/// Closes the thread's open item, if there is one.
pub async fn close_item(ctx: &Arc<Ctx>, thread_id: &str, by: &Authority, state: &str) {
    let open = ctx
        .store
        .with_conn(|c| open_item(c, thread_id))
        .ok()
        .flatten();
    if let Some(item) = open {
        crate::attention::close_and_tell(ctx, &item, by, state).await;
    }
}

fn item_actions(projects: &[(String, String)]) -> Vec<AttentionAction> {
    let mut reply = crate::attention::action("reply", "Reply", Some("primary"));
    reply.input = Some(AttentionInput {
        kind: "text".into(),
        options: Vec::new(),
        multiple: false,
    });
    let mut move_ = crate::attention::action("move", "Move", None);
    move_.input = Some(AttentionInput {
        kind: "choice".into(),
        options: projects.iter().map(|(id, _)| id.clone()).collect(),
        multiple: false,
    });
    vec![
        reply,
        crate::attention::action("draft", "Draft a reply", None),
        crate::attention::action("agent_reply", "Let the agent reply", None),
        crate::attention::action("dismiss", "Dismiss", None),
        move_,
    ]
}

/// The id of a thread's item, up to the seq of the message that raised it.
pub(super) fn item_prefix(thread_id: &str) -> String {
    format!("control-plane:{ITEM_KIND}:{thread_id}:")
}

/// One item per thread while a message waits: a burst updates the open one.
async fn raise_or_touch(ctx: &Arc<Ctx>, thread_id: &str) {
    let (open, first) = ctx
        .store
        .with_conn(|c| Ok((open_item(c, thread_id)?, first_unanswered(c, thread_id)?)))
        .unwrap_or((None, None));
    if let Some(open) = open {
        crate::attention::touch(ctx, &open).await;
        return;
    }
    let (Some(first), Some(thread)) = (first, get(ctx, thread_id)) else {
        return;
    };
    let text: String = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT text FROM messages WHERE thread_id = ?1 AND seq = ?2",
                params![thread_id, first],
                |r| r.get(0),
            )
        })
        .unwrap_or_default();
    let projects = crate::federation::known_projects(ctx).await;
    let record = crate::attention::item(
        format!("{}{first}", item_prefix(thread_id)),
        Some(thread_id.to_owned()),
        ITEM_KIND,
        AttentionSeverity::Info,
        title(&thread),
        first_line(&text),
        item_actions(&projects),
    );
    let _ = crate::attention::raise(ctx, record).await;
}

// --- going quiet ------------------------------------------------------------------------------------------

/// An older version kept a conversation nobody waits in as work in progress
/// (D-103): each one is written again, as what it is.
pub async fn end_running(ctx: &Arc<Ctx>) {
    let running: Vec<String> = ctx
        .store
        .with_conn(|c| {
            c.prepare("SELECT id FROM activities WHERE kind = ?1 AND observed_state = 'running'")?
                .query_map([KIND], |r| r.get(0))?
                .collect()
        })
        .unwrap_or_default();
    for id in running {
        publish(ctx, &id).await;
    }
}

/// Threads with no message for a day and no open item are over: their text goes
/// some days later ([`purge`]).
pub fn end_quiet(ctx: &Ctx) {
    let now = now_ms();
    let _ = ctx.store.with_conn(|c| {
        c.execute(
            "UPDATE message_threads SET ended_at = ?2 WHERE ended_at IS NULL AND last_at < ?1
               AND NOT EXISTS (SELECT 1 FROM attention t WHERE t.activity_id = message_threads.id
                               AND t.kind = 'message' AND t.state = 'open')",
            params![now - QUIET_MS, now],
        )
        .map(|_| ())
    });
}

/// How many threads ended more than `days` ago go, with their text (D87).
pub fn purge(conn: &Connection, now: i64, days: i64) -> rusqlite::Result<usize> {
    let cutoff = now - days * 86_400_000;
    conn.execute(
        "DELETE FROM messages WHERE thread_id IN (SELECT id FROM message_threads WHERE ended_at < ?1)",
        [cutoff],
    )?;
    conn.execute("DELETE FROM message_threads WHERE ended_at < ?1", [cutoff])
}

// --- reading ---------------------------------------------------------------------------------------------

/// The messages of a thread between two seqs, in the order of `order`, as the
/// chat's `read` and the Console's panel show them (A24).
fn messages_of(
    ctx: &Ctx,
    thread_id: &str,
    (after, before): (i64, i64),
    order: &str,
    limit: u32,
) -> Result<Vec<Value>, Error> {
    ctx.store
        .with_conn(|c| {
            let mut statement = c.prepare(&format!(
                "SELECT seq, role, from_label, text, at, attachments, by FROM messages
                 WHERE thread_id = ?1 AND seq > ?2 AND seq < ?3 ORDER BY seq {order} LIMIT ?4",
            ))?;
            statement
                .query_map(params![thread_id, after, before, limit], |r| {
                    let mut message = json!({
                        "id": r.get::<_, i64>(0)?.to_string(),
                        "role": r.get::<_, String>(1)?,
                        "from": { "label": r.get::<_, String>(2)? },
                        "text": r.get::<_, String>(3)?,
                        "at": r.get::<_, i64>(4)?,
                    });
                    if let Some(attachments) = parse(r.get(5)?) {
                        message["attachments"] = attachments;
                    }
                    if let Some(by) = r.get::<_, Option<String>>(6)? {
                        message["by"] = json!(by);
                    }
                    Ok(message)
                })?
                .collect()
        })
        .map_err(super::db_err)
}

/// How the project was found, as the frame says it.
fn project_of(ctx: &Ctx, thread: &Thread) -> Value {
    let Some(id) = &thread.project_id else {
        return Value::Null;
    };
    let name = ctx
        .projects_cache()
        .unwrap_or_default()
        .iter()
        .find(|p| p["id"].as_str() == Some(id))
        .and_then(|p| p["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| id.clone());
    json!({ "id": id, "name": name, "how": thread.linked_by.clone().unwrap_or(Value::Null) })
}

/// What a thread says of itself: the fields of the `item` frame of A25 that do
/// not depend on an open item, plus `messages` and `cursor` (A24, A30).
pub fn read(
    ctx: &Arc<Ctx>,
    request: super::ThreadRequest,
    scope: Option<Scope>,
) -> Result<Value, Error> {
    let id = match (&request.thread_id, &request.external_id) {
        (Some(id), _) => id.clone(),
        (None, Some(external)) => activity_id_of(external),
        (None, None) => return Err(remote("invalid_request", "Name the thread.")),
    };
    let Some(thread) = get(ctx, &id) else {
        return Err(remote("not_found", "no such thread"));
    };
    // An agent reads its own project's threads, and a conversation iii cloud opened the shared ones.
    if let Some(scope) = &scope
        && !scope.allows(thread.project_id.as_deref(), KIND)
    {
        return Err(remote("not_found", "no such thread"));
    }
    let limit = request.limit.unwrap_or(100).clamp(1, 200);
    let mut earlier = None;
    let messages = if request.newest {
        let before = match &request.before {
            Some(before) => before
                .parse()
                .map_err(|_| remote("invalid_request", "Unknown `before`."))?,
            None => i64::MAX,
        };
        // One more than the page says whether there are earlier ones.
        let mut messages = messages_of(ctx, &id, (0, before), "DESC", limit + 1)?;
        let more = messages.len() > limit as usize;
        messages.truncate(limit as usize);
        messages.reverse();
        earlier = Some(messages.first().filter(|_| more).map(|m| m["id"].clone()));
        messages
    } else {
        let after = request.after.as_deref().and_then(|a| a.parse().ok());
        messages_of(ctx, &id, (after.unwrap_or(0), i64::MAX), "ASC", limit)?
    };
    let cursor = messages
        .last()
        .and_then(|m| m["id"].as_str().map(str::to_owned))
        .or_else(|| request.after.clone());
    let item_id = ctx.store.with_conn(|c| open_item(c, &id)).ok().flatten();
    let mut body = json!({
        "thread_id": id,
        "channel": thread.channel,
        "why": thread.why,
        "from": { "label": thread.sender_label },
        "where": thread.place,
        "project": project_of(ctx, &thread),
        "context": thread.context,
        "brief": super::brief::said(ctx, &thread),
        "brief_state": thread.brief_state,
        "draft": thread.draft,
        "draft_state": thread.draft_state,
        "reply_as": thread.sends_as,
        "item_id": item_id,
        "messages": messages,
    });
    if let Some(cursor) = cursor {
        body["cursor"] = json!(cursor);
    }
    if let Some(earlier) = earlier {
        body["earlier"] = json!(earlier);
    }
    Ok(body)
}

/// The words a closed item of a thread says it was answered in.
pub fn resolved_in(ctx: &Ctx, item_id: &str, state: &str) -> String {
    if state == "dismissed" {
        return "Dismissed".into();
    }
    // Who closed the item says where; the agent's words say it was the agent.
    let found: Option<(Option<String>, Option<String>, String)> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT a.resolved_by, (SELECT m.role FROM messages m WHERE m.thread_id = t.id AND m.role != 'contact'
                                        ORDER BY m.seq DESC LIMIT 1), t.channel_label
                 FROM attention a JOIN message_threads t ON t.id = a.activity_id WHERE a.id = ?1",
                [item_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .ok()
        .flatten();
    let Some((resolved_by, role, label)) = found else {
        return "Answered on the machine".into();
    };
    let origin = resolved_by
        .and_then(|b| serde_json::from_str::<Value>(&b).ok())
        .and_then(|b| b["origin"].as_str().map(str::to_owned));
    match (role.as_deref(), origin.as_deref()) {
        (Some("agent"), _) => "Answered by your agent".into(),
        (_, Some("cloud")) => "Answered in iii cloud".into(),
        (_, Some("channel")) => format!("Answered in {label}"),
        _ => "Answered on the machine".into(),
    }
}

/// The `item` frame of an open message item (A25): everything the person needs to answer,
/// the unanswered messages cut to fit `budget` bytes.
pub fn item_frame(ctx: &Ctx, item_id: &str, actions_json: &str, budget: usize) -> Option<Value> {
    let thread_id: String = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT activity_id FROM attention WHERE id = ?1",
                [item_id],
                |r| r.get::<_, Option<String>>(0),
            )
        })
        .ok()
        .flatten()?;
    let thread = get(ctx, &thread_id)?;
    let first = ctx
        .store
        .with_conn(|c| first_unanswered(c, &thread_id))
        .ok()
        .flatten()
        .unwrap_or(0);
    let mut messages: Vec<Value> = messages_of(
        ctx,
        &thread_id,
        (first.saturating_sub(1), i64::MAX),
        "ASC",
        200,
    )
    .ok()?
    .into_iter()
    .filter(|m| m["role"] == "contact")
    .map(|mut m| {
        m.as_object_mut().map(|o| o.remove("role"));
        m.as_object_mut().map(|o| o.remove("by"));
        m
    })
    .collect();
    let mut size = 0;
    let mut kept = 0;
    for message in &messages {
        size += message.to_string().len();
        if size > budget && kept > 0 {
            break;
        }
        kept += 1;
    }
    messages.truncate(kept.max(1).min(messages.len()));
    let actions: Vec<String> = serde_json::from_str::<Vec<Value>>(actions_json)
        .unwrap_or_default()
        .iter()
        .filter_map(|a| a["id"].as_str().map(str::to_owned))
        .collect();
    Some(json!({
        "item_id": item_id,
        "kind": ITEM_KIND,
        "thread_id": thread_id,
        "channel": thread.channel,
        "why": thread.why,
        "from": { "label": thread.sender_label },
        "where": thread.place,
        "messages": messages,
        "project": project_of(ctx, &thread),
        "context": thread.context,
        "brief": super::brief::said(ctx, &thread),
        "brief_state": thread.brief_state,
        "draft": thread.draft,
        "draft_state": thread.draft_state,
        "reply_as": thread.sends_as,
        "actions": actions,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_external_id_is_the_channel_and_sixteen_hex_of_the_refs_hash() {
        let id = external_id("slack", "T1:D2");
        let (channel, hash) = id.split_once(':').unwrap();
        assert_eq!(channel, "slack");
        assert_eq!(hash.len(), 16);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(id, external_id("slack", "T1:D2"));
        assert_ne!(id, external_id("slack", "T1:D3"));
        // The address is not in it.
        assert!(!id.contains("T1"));
    }

    #[test]
    fn a_brief_from_before_the_three_sentences_is_what_the_person_wants() {
        let old = json!({ "text": "Bob asks about the deploy.", "facts": [{ "ref": "KAN-1" }] });
        assert_eq!(
            brief_of(old),
            json!({ "wants": "Bob asks about the deploy.", "matters": null, "reply": null,
                    "facts": [{ "ref": "KAN-1" }], "risk": null })
        );
        let new = json!({ "wants": "w", "matters": "m", "reply": null, "facts": [], "risk": null });
        assert_eq!(brief_of(new.clone()), new);
    }

    fn thread_of(place: Option<Value>, sender: &str) -> Thread {
        Thread {
            id: "t".into(),
            channel: "slack".into(),
            channel_label: "Slack".into(),
            account: None,
            thread_ref: "r".into(),
            project_id: None,
            linked_by: None,
            why: None,
            place,
            sender_label: sender.into(),
            context: None,
            brief: None,
            brief_state: None,
            brief_session: None,
            brief_turn: None,
            draft: None,
            draft_state: None,
            draft_turn: None,
            draft_mode: None,
            draft_by: None,
            opened_at: 0,
            last_at: 0,
            sends_as: None,
        }
    }

    #[test]
    fn the_title_says_who_and_where() {
        let dm = thread_of(Some(json!({ "kind": "dm" })), "Bob");
        assert_eq!(title(&dm), "Bob · Slack DM");
        let channel = thread_of(Some(json!({ "kind": "channel", "label": "#ops" })), "Ann");
        assert_eq!(title(&channel), "Ann · Slack #ops");
        let nothing = thread_of(None, "");
        assert_eq!(title(&nothing), "Someone · Slack");
    }

    #[test]
    fn the_text_of_a_thread_goes_thirty_days_after_it_ended_and_not_before() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path()).unwrap();
        let now = 100 * 86_400_000_i64;
        store
            .with_conn(|conn| {
            for (id, ended) in [("old", Some(now - 31 * 86_400_000)), ("recent", Some(now - 86_400_000)), ("open", None)] {
                conn.execute(
                    "INSERT INTO message_threads (id, channel, channel_label, thread_ref, sender_label, opened_at, last_at, ended_at)
                     VALUES (?1, 'slack', 'Slack', ?1, 'Bob', 1, 1, ?2)",
                    params![id, ended],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO messages (thread_id, seq, from_id, from_label, role, text, at) VALUES (?1, 1, 'u', 'Bob', 'contact', 'hi', 1)",
                    [id],
                )
                .unwrap();
            }
            purge(conn, now, 30).unwrap();
            let left: Vec<String> = conn
                .prepare("SELECT id FROM message_threads ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(left, ["open", "recent"]);
            let texts: i64 = conn
                .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
                .unwrap();
            assert_eq!(texts, 2);
                Ok(())
            })
            .unwrap();
    }
}
