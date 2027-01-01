//! The 49 `session::*` functions: 45 session operations (among them
//! `session::read-attachment`, `session::search`, `session::archive`,
//! `session::unarchive`, `session::settle`, `session::reopen`,
//! `session::snooze`, `session::unsnooze`, `session::groups::*`,
//! `session::mark-read`, `session::mark-unread`, `session::pin`,
//! `session::unpin` and `session::sizes`) plus the four functions of the two
//! chat mention providers, `session::mention::*` (`@session`) and
//! `session::attachments::mention::*` (`@attachment`).
//!
//! Each `<verb>.rs` holds the request/response types (serde +
//! `schemars::JsonSchema`, so the SDK emits request/response schemas)
//! and a `pub async fn handle(deps, req)` that the registration closure
//! wraps. BDD scenarios call the same `handle` functions directly, so
//! engine-free tests exercise the exact production code path
//! (handler -> service -> store -> emitter -> filters).

pub mod append;
pub mod append_many;
pub mod archive;
pub mod attachment_mention;
pub mod create;
pub mod delete;
pub mod delete_attachment;
pub mod ensure;
pub mod fork;
pub mod get;
pub mod get_attachment;
pub mod get_message;
pub mod groups_assign;
pub mod groups_delete;
pub mod groups_list;
pub mod groups_save;
pub mod list;
pub mod list_attachments;
pub mod mark_read;
pub mod mark_unread;
pub mod mention;
pub mod messages;
pub mod messages_range;
pub mod messages_tail;
pub mod patch_meta;
pub mod pin;
pub mod put_attachment;
pub mod read_attachment;
pub mod reopen;
pub mod search;
pub mod set_active_leaf;
pub mod set_draft;
pub mod set_harness;
pub mod set_meta;
pub mod set_status;
pub mod settle;
pub mod sizes;
pub mod snooze;
pub mod store_protocol;
pub mod unarchive;
pub mod unpin;
pub mod unsnooze;
pub mod update_message;
pub mod upload_abort;
pub mod upload_chunk;
pub mod upload_finish;
pub mod upload_start;
pub mod upload_status;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::configuration::AppState;
use crate::error::SessionError;
use crate::events::EventSink;
use crate::service::SessionService;

/// Everything a function handler needs. Built fresh per call from the live
/// [`SessionRuntime`](crate::runtime::SessionRuntime), so a config reload that
/// swapped the adapter is picked up by the next call. The sink is
/// mode-dependent: fs mode publishes through the local `Emitter`; bridge mode
/// forwards envelopes to the main instance (`RemotePublisher`).
pub struct Deps {
    pub service: Arc<SessionService>,
    pub sink: Arc<dyn EventSink>,
}

/// Register one typed handler under `id`, mapping `SessionError` into
/// the bus error shape (`code: message`). Each call snapshots the live
/// runtime's `service` + `sink` from [`AppState`], so handlers never capture a
/// stale adapter across a hot-reload. `internal` hides the function from the
/// discoverable `engine::functions::list` (mutating/plumbing surface stays
/// callable by id); see harness's iii-permissions.yaml.
///
/// Every `session::*` function is registered with `trace_hidden: true`
/// metadata: session bookkeeping fires on every agent turn and would drown
/// trace timelines, so trace UIs hide these spans by default (users can
/// unhide them from the span filter). See
/// workers/docs/sops/trace-hidden-functions.md.
fn register<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    state: &AppState,
    id: &str,
    description: &str,
    internal: bool,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, SessionError>> + Send + 'static,
{
    let metadata = if internal {
        json!({ "internal": true, "trace_hidden": true })
    } else {
        json!({ "trace_hidden": true })
    };
    register_with_metadata(iii, state, id, description, metadata, handler);
}

/// [`register`] with explicit registration metadata (the mention provider's
/// get function carries its descriptor there).
fn register_with_metadata<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    state: &AppState,
    id: &str,
    description: &str,
    metadata: serde_json::Value,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, SessionError>> + Send + 'static,
{
    let state = state.clone();
    let reg = RegisterFunction::new_async(move |req: Req| {
        let state = state.clone();
        let handler = handler.clone();
        async move {
            let deps = {
                let rt = state.runtime.read().await;
                Arc::new(Deps {
                    service: rt.service.clone(),
                    sink: rt.sink.clone(),
                })
            };
            crate::store::request_scope(handler(deps, req))
                .await
                .map_err(Error::from)
        }
    })
    .description(description)
    .metadata(metadata);
    iii.register_function(id, reg);
}

pub fn register_all(iii: &Arc<IIIClient>, state: &AppState) {
    register(
        iii,
        state,
        "session::create",
        "Create a session at status idle; calls session::on-created.",
        true,
        |d, r| async move { create::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::ensure",
        "Idempotently ensure a session with a given id exists; calls session::on-created only when it creates.",
        true,
        |d, r| async move { ensure::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::get",
        "Read one session's metadata (null when unknown).",
        false,
        |d, r| async move { get::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::list",
        "List sessions with pagination, ordering (created/updated, archived_desc, size_desc, snoozed_asc, settled_desc), status/kinds/harnesses/roots/metadata/archived/settled/snoozed/unread/grouped/pinned filters, and optional tree sizes (include_size, the page's trees unless size_desc or include_totals needs them all) and totals over the whole filtered set (include_totals; limit 0 returns only the totals). In size_desc and archived_desc, pages can skip or repeat a session whose size or archive date changed between calls: dedupe by id.",
        false,
        |d, r| async move { list::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::set-meta",
        "Update a session's title/description/metadata; calls session::on-meta-updated. Metadata replaces the whole stored map, all but `archived_at` and `context_kept`, which stay as stored: to change some keys, use session::patch-meta.",
        true,
        |d, r| async move { set_meta::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::patch-meta",
        "Merge a session's title/description and named metadata keys (`set` replaces each key whole, `unset` removes keys, every other key is kept) under the session's write lock; calls session::on-meta-updated once with the merged metadata.",
        true,
        |d, r| async move { patch_meta::handle(&d, r).await },
    );
    // Listed (not internal): the apps show their archive controls only when
    // the engine's function list has session::archive (chat-archive D6).
    // iii-permissions.yaml denies archive and unarchive to agents, next to
    // the other metadata writes.
    register(
        iii,
        state,
        archive::FUNCTION_ID,
        "Archive a root conversation: set metadata.archived_at (now, or `at` for an import: epoch ms, at most now) under the session's write lock without bumping updated_at. Only session::archive and session::unarchive write archived_at. Its sub-agents and side chats count as archived with it. Already archived: changed false, the first archived_at kept, no event. Calls session::on-meta-updated.",
        false,
        |d, r| async move { archive::handle(&d, r).await },
    );
    register(
        iii,
        state,
        unarchive::FUNCTION_ID,
        "Unarchive a root conversation: remove metadata.archived_at under the session's write lock without bumping updated_at, so it returns to its old place in the list. Not archived: changed false, no event. Calls session::on-meta-updated.",
        false,
        |d, r| async move { unarchive::handle(&d, r).await },
    );
    // Listed for the same reason: a client offers settling, snooze, groups and
    // pins only when the engine has them. iii-permissions.yaml denies the
    // writes to agents.
    register(
        iii,
        state,
        settle::FUNCTION_ID,
        "Settle a root conversation: it is done, and still there. Sets metadata.settled under the session's write lock without bumping updated_at; transcript and files stay as they are. It opens again by itself when somebody writes in it, a new turn begins or a turn fails, and while anything in it still works it counts as open. Ends a snooze; an archived one is refused. Settled already: changed false, no event. Calls session::on-meta-updated, and session::on-settled-changed once nothing in it works.",
        false,
        |d, r| async move { settle::handle(&d, r).await },
    );
    register(
        iii,
        state,
        reopen::FUNCTION_ID,
        "Open a settled root conversation again: remove metadata.settled under the session's write lock without bumping updated_at. Not settled: changed false, no event. Calls session::on-meta-updated, and session::on-settled-changed unless something in it still worked.",
        false,
        |d, r| async move { reopen::handle(&d, r).await },
    );
    register(
        iii,
        state,
        snooze::FUNCTION_ID,
        "Put a root conversation to sleep until `until` (epoch ms, after now), or, without it, until session::unsnooze: set metadata.snoozed under the session's write lock without bumping updated_at. Asleep already: the new time counts. Its sub-agents and side chats sleep with it, and an archived one is refused. session::list compares it with now. Calls session::on-meta-updated, and once more when the time has come, with metadata.snoozed.woke_at.",
        false,
        |d, r| async move { snooze::handle(&d, r).await },
    );
    register(
        iii,
        state,
        unsnooze::FUNCTION_ID,
        "Wake a snoozed root conversation: remove metadata.snoozed under the session's write lock without bumping updated_at. With `since` (epoch ms) a snooze that began later stays. Nothing to end: changed false, no event. Calls session::on-meta-updated.",
        false,
        |d, r| async move { unsnooze::handle(&d, r).await },
    );
    register(
        iii,
        state,
        groups_list::FUNCTION_ID,
        "The person's chat groups by position, each with the ids of its conversations, archived and snoozed ones included. A group exists as long as a conversation carries it (metadata.chat_group).",
        false,
        |d, r| async move { groups_list::handle(&d, r).await },
    );
    register(
        iii,
        state,
        groups_save::FUNCTION_ID,
        "Make a chat group, or change its name, icon, colour or place, for all of its conversations at once; `session_ids` join it. `revision` guards against a change made meanwhile (session/conflict). Calls session::on-meta-updated for each conversation that changed.",
        false,
        |d, r| async move { groups_save::handle(&d, r).await },
    );
    register(
        iii,
        state,
        groups_assign::FUNCTION_ID,
        "Move root conversations into a chat group, or, without group_id, out of theirs. Calls session::on-meta-updated for each one that moved.",
        false,
        |d, r| async move { groups_assign::handle(&d, r).await },
    );
    register(
        iii,
        state,
        groups_delete::FUNCTION_ID,
        "End a chat group: take it off its conversations, which stay. Answers with the group and their ids, which session::groups::save takes to bring it back. Calls session::on-meta-updated for each.",
        false,
        |d, r| async move { groups_delete::handle(&d, r).await },
    );
    register(
        iii,
        state,
        mark_read::FUNCTION_ID,
        "The person has seen a root conversation up to `at` (epoch ms, now without it): move metadata.read_at forward, never back, under the session's write lock without bumping updated_at. It is unread when a turn came to its end (status done, not stopped) after that, by status_since. Seen as far before: changed false, no event. Calls session::on-meta-updated.",
        false,
        |d, r| async move { mark_read::handle(&d, r).await },
    );
    register(
        iii,
        state,
        mark_unread::FUNCTION_ID,
        "Mark a root conversation's last result unread: put metadata.read_at right before status_since, without bumping updated_at. Refused without a finished turn. Unread already: changed false, no event. Calls session::on-meta-updated.",
        false,
        |d, r| async move { mark_unread::handle(&d, r).await },
    );
    register(
        iii,
        state,
        pin::FUNCTION_ID,
        "Pin a root conversation, or move its pin: set metadata.pinned { at, position } under the session's write lock without bumping updated_at. The lowest position is on top. A new pin goes on top, or right `above` or `below` another pinned conversation. Already pinned there: changed false, no event. Calls session::on-meta-updated.",
        false,
        |d, r| async move { pin::handle(&d, r).await },
    );
    register(
        iii,
        state,
        unpin::FUNCTION_ID,
        "Unpin a conversation: remove metadata.pinned under the session's write lock without bumping updated_at. Not pinned: changed false, no event. Calls session::on-meta-updated.",
        false,
        |d, r| async move { unpin::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::set-harness",
        "Move a session to another harness: store `harness` (a worker name), record the one it replaces in `earlier_harnesses` when it ran, and remove the metadata keys named in `unset`, under the session's write lock; calls session::on-meta-updated with the new harness. Internal: harness::switch is its caller.",
        true,
        |d, r| async move { set_harness::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::set-draft",
        "Park (or clear) the session's unsent composer input — text and attachment ids; event-silent, read back on SessionMeta.draft / draft_attachments.",
        true,
        |d, r| async move { set_draft::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::set-status",
        "Set status idle/working/done/error, with `reason` in words and, on error, `failure` { code, resets_at_ms? }; calls session::on-status-changed (no-op when unchanged).",
        true,
        |d, r| async move { set_status::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::delete",
        "Delete a session and its entries; calls session::on-deleted.",
        true,
        |d, r| async move { delete::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::append",
        "Append one entry (idempotent on entry_id); calls session::on-message-added.",
        true,
        |d, r| async move { append::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::append-many",
        "Append several message entries in order; calls session::on-message-added per entry.",
        true,
        |d, r| async move { append_many::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::update-message",
        "Replace a message entry's content (optimistic concurrency via expected_revision); calls session::on-message-updated.",
        true,
        |d, r| async move { update_message::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::messages",
        "Load the active path as messages with entry ids, oldest first; pagination and role filtering.",
        false,
        |d, r| async move { messages::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::get-message",
        "Read a single entry by id (null when unknown).",
        false,
        |d, r| async move { get_message::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::messages-tail",
        "Newest page of the active path, walking backwards in block-aligned pages (a run of function calls never splits) with activity runs collapsed to placeholders; the reader a chat UI opens a session with.",
        false,
        |d, r| async move { messages_tail::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::messages-range",
        "Full entries for a span (from/to) or list (entry_ids) of the active path — how a reader fetches the calls a collapsed run left out.",
        false,
        |d, r| async move { messages_range::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::fork",
        "Copy history up to an entry into a new session (copy-on-fork); calls session::on-created.",
        true,
        |d, r| async move { fork::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::set-active-leaf",
        "Move the active path to end at a given entry (branch switch).",
        true,
        |d, r| async move { set_active_leaf::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::put-attachment",
        "Store an attachment's original bytes (base64) for a session and return the `file` content block that references it, under a name no other file of the session has; event-silent. A larger file goes in parts: session::upload-start.",
        true,
        |d, r| async move { put_attachment::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::upload-start",
        "Open an upload in parts for an attachment too large for one message; answers its id, the name the file will have and the most bytes a chunk takes. Send a client_key of your own, so that a start sent again answers the same upload. Event-silent.",
        true,
        |d, r| async move { upload_start::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::upload-chunk",
        "Send the next bytes (base64) of an upload, from the offset last answered as received; a chunk already held is answered again without effect.",
        true,
        |d, r| async move { upload_chunk::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::upload-status",
        "How many bytes of an upload are held, to go on from there after a dropped connection.",
        true,
        |d, r| async move { upload_status::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::upload-finish",
        "Turn an upload with all of its bytes into an attachment and return what session::put-attachment does; safe to send again.",
        true,
        |d, r| async move { upload_finish::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::upload-abort",
        "Give up an upload and remove its bytes.",
        true,
        |d, r| async move { upload_abort::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::get-attachment",
        "Read one stored attachment's metadata and bytes, whole or a piece (offset, length) of a large file (null when unknown).",
        false,
        |d, r| async move { get_attachment::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::list-attachments",
        "List the metadata of every attachment stored for a session.",
        false,
        |d, r| async move { list_attachments::handle(&d, r).await },
    );
    register(
        iii,
        state,
        "session::delete-attachment",
        "Delete one stored attachment no transcript entry references (e.g. a chip removed from the composer); also drops it from the draft. Event-silent.",
        true,
        |d, r| async move { delete_attachment::handle(&d, r).await },
    );
    // The agent's way into an attached file: text and office documents in
    // windows, a recipe for everything else. The handler converts a document
    // and probes the engine for the recipes' functions through the worker's
    // client.
    let bus = Arc::new(read_attachment::EngineBus::new(iii.clone()));
    register(
        iii,
        state,
        read_attachment::FUNCTION_ID,
        "Read a file attached to a chat by its attachment id (a_…; session_id optional): a text file, or an office document as markdown, as characters in windows (offset, max_chars, next_offset), and for a PDF, image or any other file `how_to_read`, the exact calls that convert it to markdown or save a copy in a temporary folder outside your working folder on this engine. Null when unknown.",
        false,
        move |d, r| {
            let bus = bus.clone();
            async move { read_attachment::handle(&d, bus.as_ref(), r).await }
        },
    );
    register(
        iii,
        state,
        search::FUNCTION_ID,
        "Find another chat (session, conversation) by its title, by what was said in it, by a pull request it created or mentions (`#12`, `owner/repo#12` or the link; `pull_request.source` says which), or by the branch it was on at its last turn (the name, or a start or part of it). Fuzzy: word starts and typos match, over user/assistant message text. Returns sessions best first, each with the title's matched ranges and, when the messages matched, a snippet of the best message (entry_id, role, text, ranges). Defaults to user sessions; kinds, roots and archived (exclude/only/any, a sub-agent of an archived conversation counting as archived) filter. `origin` (an entry-origin subset, e.g. {memory_bank}) searches only the assistant messages stamped with it and the user messages they answer, skips titles, and echoes the filter's keys as snippet.origin.",
        false,
        |d, r| async move { search::handle(&d, r).await },
    );
    register(
        iii,
        state,
        sizes::FUNCTION_ID,
        "The disk space of each conversation's tree (the session, its sub-agents and side chats): bytes, transcript_bytes (the logs as stored), attachment_bytes and sessions, what deleting the tree frees. At most 500 ids; an unknown id is left out.",
        false,
        |d, r| async move { sizes::handle(&d, r).await },
    );
    // The chat mention provider: plumbing for the console's `@session:` menu
    // and pills, so internal (agents read sessions through session::get).
    register(
        iii,
        state,
        mention::SEARCH_FN,
        "Search sessions for the chat @session mention menu, by title words or session id; best match first. Archived conversations, their sub-agents and side chats are left out.",
        true,
        |d, r| async move { mention::search(&d, r).await },
    );
    register_with_metadata(
        iii,
        state,
        mention::GET_FN,
        "Resolve a @session(id=…) chat mention to its pill, preview card and agent summary; null for an unknown id. Declares the session mention provider.",
        mention::provider().metadata(),
        |d, r| async move { mention::get(&d, r).await },
    );
    // The `@attachment` provider: a chat's files, mentioned by attachment id.
    // Plumbing for the console and the apps, so internal; agents read a
    // mentioned file through session::read-attachment (the details call).
    register(
        iii,
        state,
        attachment_mention::SEARCH_FN,
        "Search the asking chat's attachments (context.session_id) for the @attachment mention menu, by name; newest first for an empty query. Nothing for a chat that counts as archived.",
        true,
        |d, r| async move { attachment_mention::search(&d, r).await },
    );
    register_with_metadata(
        iii,
        state,
        attachment_mention::GET_FN,
        "Resolve an @attachment(id=…) chat mention to its pill, preview card and agent summary by attachment id alone; null for an unknown id. Declares the attachment mention provider.",
        attachment_mention::provider().metadata(),
        |d, r| async move { attachment_mention::get(&d, r).await },
    );

    tracing::info!("all session::* functions registered");
}
