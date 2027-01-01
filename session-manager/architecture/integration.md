# Integrating with session-manager

The handoff contract for workers and clients that build on session-manager —
the harness, chat UIs, bot bridges, dashboards, titling/cleanup workers. It is
self-contained: everything needed to integrate is here, with the
[spec](../../tech-specs/2026-06-agentic/session-manager.md) as the design
rationale and [internals.md](internals.md) as the implementation deep-dive.

Contents: [mental model](#1-mental-model) ·
[conventions](#2-conventions) · [data types](#3-data-types) ·
[functions](#4-function-catalog) · [events](#5-reactive-integration) ·
[errors](#6-error-contract) · [patterns](#7-canonical-patterns) ·
[topologies](#8-deployment-topologies) · [boundaries](#9-boundaries) ·
[harness notes](#10-notes-for-the-harness)

## 1. Mental model

session-manager is the conversation database plus its change feed. You write
typed messages into an append-only, branchable log and read them back in
order; every mutation calls an event function (`session::on-created`,
`session::on-message-added`, ...) you observe with filters, so UIs render
live without polling and without a separate publish call. It stores and notifies — nothing else. The driver
(typically the harness) owns the loop: it appends messages, streams updates
into them, and flips the session status around turns.

Integration is always some subset of the same triangle:

1. **Write** through `session::*` mutations (create/ensure, append, update,
   set_status, ...).
2. **Render** by observing the seven event functions with your handlers and
   reconciling by `revision` + parent chain.
3. **Read back** (`messages`, `get`, `list`) for initial load, recovery, or
   non-streaming consumers.

## 2. Conventions

- **Invocation**: every function is a sync `iii.call({ function_id,
  payload, timeout_ms })` call; responses are the JSON shapes below.
- **Ids** are opaque strings assigned by the worker (`s_<uuid>`,
  `e_<uuid>`) unless you supply them (`ensure` session ids, `append`
  entry ids).
- **Timestamps** are integer milliseconds since epoch. Message timestamps
  (inside `AgentMessage`) are caller-supplied; entry/meta/event timestamps
  are worker-assigned. Never sort by them — order is the parent chain.
- **Errors** are strings beginning with a stable code: `session/<snake>:
  message`. Match on the code substring (the SDK may prefix transport
  framing). Reads (`get`, `get_message`) return `null` instead of erroring
  for unknown ids.
- **Pagination**: `limit` (operator-configurable via the `configuration`
  worker under id `session-manager`; defaults: 50 when omitted, hard cap 500)
  + opaque `cursor`. Re-send the same filters/order with a cursor; a list
  cursor used with a different `order` is rejected (`session/invalid_cursor`).
- **Agent exposure is deny-by-default.** An in-run agent that can write here
  can rewrite its own transcript. Deny every mutation, all of
  `session::store::*`, and the internal `session::on-config-change` reload
  hook, and expose reads only in single-tenant deployments.

## 3. Data types

Exactly the spec's cross-cutting contracts (TypeScript notation; the wire is
plain JSON):

```typescript
type Role = "user" | "assistant" | "function_result" | "custom";
type SessionStatus = "idle" | "working" | "done" | "error";

type ContentBlock =
  | { type: "text"; text: string }
  | { type: "image"; mime: string; data: string; attachment_id?: string }
      // base64; attachment_id links the inline copy to its stored original so
      // readers may ask for data: "" and fetch lazily (include_image_data)
  | { type: "file"; attachment_id: string; name: string; mime: string; size: number }
      // reference to a stored attachment (session::put-attachment); bytes never inline
  | { type: "thinking"; text: string; signature?: string }
  | { type: "function_call"; id: string; function_id: string; arguments: unknown }
  | { type: "function_result"; function_call_id: string; content: ContentBlock[]; is_error?: boolean };

type AgentMessage =
  | { role: "user"; content: ContentBlock[]; timestamp: number }
  | { role: "assistant"; content: ContentBlock[];
      stop_reason: "end" | "length" | "function_call" | "aborted" | "error";
      native_stop_reason?: string; error_message?: string;
      error_kind?: "auth_expired" | "rate_limited" | "context_overflow" | "transient" | "permanent";
      warnings?: string[]; usage?: Usage; model: string; provider: string; timestamp: number }
  | { role: "function_result"; function_call_id: string; function_id: string;
      content: ContentBlock[]; details: unknown; is_error: boolean; timestamp: number }
  | { role: "custom"; custom_type: string; content: ContentBlock[];
      display?: string; details?: unknown; timestamp: number };

type SessionEntry =                       // what get_message returns
  | { kind: "message"; id: string; parent_id: string | null; timestamp: number;
      revision: number; origin?: Record<string, unknown>; sender?: MessageSender;
      message: AgentMessage }
  | { kind: "custom";  id: string; parent_id: string | null; timestamp: number;
      revision: number; origin?: Record<string, unknown>; custom_type: string; data: unknown };

// Who sent a message that no person at this chat did. Ignore an unknown kind.
type MessageSender = { kind: "session"; session_id: string; title?: string };

type SessionKind = "user" | "automation" | "e2e";

type SessionMeta = {
  session_id: string; title: string; description: string;
  status: SessionStatus; status_reason?: string;
  status_failure?: { code: string; resets_at_ms?: number };
                                          // why the last turn failed, on "error" only:
                                          // "llm.usage_limit" with the limit's reset
  status_since?: number;                  // when the status last changed (ms); not moved by a
                                          // new reason, a rename or a message
  kind: SessionKind;                      // who the session is for; fixed at creation
                                          // ("user" for records written before it existed)
  harness?: string;                       // the harness that runs it ("iii", "claude-code"); set at
                                          // creation, changed only by session::set-harness;
                                          // absent = metadata.agent, else "iii"
  earlier_harnesses?: { harness: string; message_count: number }[];
                                          // the harnesses that ran it before a set-harness, each once,
                                          // last run last, at most 8; may name the current one
  metadata?: Record<string, unknown>;     // app-defined; THE tenancy hook
  forked_from?: string;                   // set on sessions created by fork
  draft?: string;                         // unsent composer input (set-draft only)
  created_at: number; updated_at: number;
  message_count: number;                  // kind:"message" entries only
};
```

Two different "custom" things — don't conflate them:

- A **custom message** (`role: "custom"` inside a `kind: "message"` entry) is
  a transcript item, rendered in order (system notices, UI markers).
- A **custom entry** (`kind: "custom"`) is bookkeeping *about* the
  conversation (e.g. the harness's compaction record); it is invisible to
  `session::messages` unless `include_custom` is set, never counted in
  `message_count`, and never matches a `roles` filter.

## 4. Function catalog

All functions are registered with JSON Schemas (`iii call engine::workers::info
name=session-manager` / `get function info`); the shapes below are the contract.

### Lifecycle

```typescript
// session::create — new session at status "idle". Calls session::on-created.
{ title?, description?, metadata?, kind?, harness? } -> { session_id, meta: SessionMeta }
//   kind: "user" (default) | "automation" | "e2e"; unknown values are rejected
//   harness: a worker name ("iii", "claude-code"); anything else is session/invalid_request

// session::ensure — idempotently ensure a caller-chosen id exists.
// Creates (and calls session::on-created) only when missing; otherwise a pure
// read: created=false, title/description/metadata/kind/harness are NOT applied.
{ session_id, title?, description?, metadata?, kind?, harness? } -> { session_id, meta, created: boolean }

// session::get — null when unknown.
{ session_id } -> { meta } | null

// session::list — pagination + filters.
{ limit?, cursor?, status?, metadata?, order?, kinds?, harnesses?, roots?, side_chats?,
  archived?, settled?, snoozed?, grouped?, pinned?, include_size?, include_totals? }
  -> { sessions: (SessionMeta & { size?: SessionSize })[], next_cursor?, totals?: { count, bytes? } }
//   order: "created_asc" | "created_desc" | "updated_desc" (default)
//          | "archived_desc" (own metadata.archived_at newest first, then updated_at, then id;
//            unarchived last) | "size_desc" (tree size largest first, then id)
//          | "snoozed_asc" (own metadata.snoozed, the first to wake first, then without a time,
//            then the others; then id)
//          | "settled_desc" (own metadata.settled newest first, then as archived_desc)
//   metadata: subset-equality against SessionMeta.metadata (every given key must match)
//   kinds: SessionKind[]; omit for every kind, [] matches nothing
//   harnesses: string[]; a session's harness, else metadata.agent, else "iii"; [] matches nothing
//   roots: true keeps sessions without a metadata.spawned_by key; omit/false includes sub-agents
//   side_chats: false leaves out sessions with metadata.side_chat_of
//   archived: "exclude" | "only" | "any" (default); a session counts as archived when it or an
//             ancestor (parent_session_id, else side_chat_of; cycles end the walk) has
//             metadata.archived_at
//   snoozed: "exclude" | "only" | "any" (default); a session is asleep when it or an ancestor has
//            metadata.snoozed whose until lies ahead of now or is absent
//   settled: "exclude" | "only" | "any" (default); a session is settled when it or an ancestor has
//            metadata.settled and nothing in that conversation has the status "working"
//   unread: "exclude" | "only" | "any" (default); a session is unread when it is done, not stopped,
//           and its status_since is later than its own metadata.read_at; without that key it is read
//   grouped: true keeps sessions with metadata.chat_group
//   pinned: true keeps sessions with metadata.pinned (order them by its position)
//   include_size: each row gets size (its tree: itself, sub-agents, side chats; logs as stored
//                 plus attachment files); only the page's trees are read unless size_desc or
//                 include_totals needs every tree
//   include_totals: totals over the whole filtered set (bytes, the union of the trees, only with
//                   include_size); limit 0 with include_totals returns no rows, only totals
//   all filters apply before ordering and pagination; a cursor carries its order's keys as
//   they were: in size_desc / archived_desc, pages can skip or repeat a session whose size or
//   archive date changed between calls (dedupe by id)

// session::set-meta — supplied fields replace; metadata replaces WHOLESALE, all but
// metadata.archived_at, .settled, .snoozed, .chat_group, .read_at and .pinned (only their own
// functions write them; create, ensure, patch-meta and set-harness refuse them) and
// metadata.context_kept (written with patch-meta), which keep their stored value or their absence.
// Calls session::on-meta-updated (all-fields-absent request is a silent no-op).
// Never touches SessionMeta.draft (that is session::set-draft's field) nor
// SessionMeta.kind (fixed at creation).
{ session_id, title?, description?, metadata? } -> { meta }

// session::archive / session::unarchive — set or remove a ROOT conversation's
// metadata.archived_at (epoch ms; archive's `at`, at most now, dates an import; default now)
// under the session's write lock, keeping updated_at. The only writers of archived_at:
// patch-meta (set/unset), create, ensure (creating) and set-harness (unset) refuse the key
// with session/invalid_request.
// A sub-agent or side chat (spawned_by, parent_session_id or side_chat_of) is
// session/invalid_request; unknown is session/not_found. Archive keeps the first date.
// Calls session::on-meta-updated only when changed; its timestamp is read under the
// session's write lock (equal times in one millisecond: a client re-reads to order them).
{ session_id, at? } -> { meta, changed: boolean }     // unarchive: { session_id }

// session::settle / session::reopen — set or remove a ROOT conversation's
// metadata.settled = { at, by? } (epoch ms), as archive does: write lock, updated_at kept, a child is
// session/invalid_request, and so is settling an archived one. Settled: done, still there; no
// file is touched. The mark also goes with a user message without an origin, with a status that
// goes to "working" or "error", with snooze and with unarchive; settle ends a snooze.
// by: "person" | "agent" (the conversation's own) | "other_agent" | "rule", as the caller says;
// it decides nothing here. Calls session::on-meta-updated only when changed, and
// session::on-settled-changed when what session::list counts changes.
{ session_id, by? } -> { meta, changed: boolean }     // reopen: { session_id }

// session::snooze / session::unsnooze — set or remove a ROOT conversation's
// metadata.snoozed = { at, until?, woke_at? } (epoch ms), as archive does: write lock, updated_at kept,
// the only functions that write the key, a child is session/invalid_request. until lies after now;
// omitted: no end. An archived conversation is refused. unsnooze's since (epoch ms) leaves a
// snooze alone that began later. Once until has come and somebody observes it, session::on-meta-updated
// is called once more with snoozed.woke_at set (after a restart too); who asks compares until with now.
{ session_id, until? } -> { meta }
{ session_id, since? } -> { meta, changed: boolean }

// session::mark-read / session::mark-unread — how far the person has seen a ROOT conversation,
// metadata.read_at (epoch ms), written as archive writes its key: write lock, updated_at kept,
// a child is session/invalid_request. Unread = status done, status_reason not "stopped", and
// status_since > read_at; no read_at = read (set-status writes it with the first result).
// mark-read only moves it forward, to `at` (the status_since the client showed) or now.
// mark-unread puts it 1 ms before status_since; without a result it is refused.
{ session_id, at? } -> { meta, changed: boolean }     // mark-unread: { session_id }

// session::groups::* — chat groups. Every member carries the group whole
// (metadata.chat_group = ChatGroup), so a group ends with its last member.
// ChatGroup = { id, name, icon?, color?, position, revision }
// save: a new group (no group_id, or one nobody carries) needs a session; omitted icon/color
// are none; a taken name (any case) is session/invalid_request, another revision
// session/conflict. delete answers with what save needs to bring the group back: send no
// old revision, and at most 500 ids in one call. A call that fails halfway has told of each
// session it wrote; called again, delete answers only with the rest.
// A sub-agent or a side chat is in no group: a write that makes a session one takes it out.
// Each calls session::on-meta-updated for every session it changed.
session::groups::list   {} -> { groups: (ChatGroup & { session_ids: string[] })[] }
session::groups::save   { group_id?, name, icon?, color?, position?, revision?, session_ids? }
                          -> { group: ChatGroup, missing: string[] }
session::groups::assign { session_ids, group_id? } -> { moved: string[], missing: string[] }
session::groups::delete { group_id } -> { group: ChatGroup, session_ids: string[] }

// session::pin / session::unpin — set or remove a ROOT conversation's metadata.pinned
// { at (epoch ms), position (number, the lowest on top) }, as archive does. The only writers
// of pinned; every other writer refuses it or keeps the stored value. Without a neighbour a
// new pin goes on top and a pinned one stays; so it is with one that is not pinned, which the
// answer then names in neighbour_missing.
{ session_id, above?, below? } -> { meta, changed: boolean, neighbour_missing? }
                                                 // unpin: { session_id } -> { meta, changed }

// session::sizes — each conversation's tree size (at most 500 ids; unknown ids left out).
// SessionSize = { bytes, transcript_bytes, attachment_bytes, sessions }: the logs as
// stored plus the attachment files, what harness::delete-session-tree frees. Never a replay.
{ session_ids: string[] } -> { sizes: { [session_id]: SessionSize } }

// session::set-harness — internal (harness::switch). Validates harness like create, removes the
// `unset` metadata keys, bumps updated_at, calls session::on-meta-updated; a no-op writes nothing.
// Records the harness it replaces in earlier_harnesses when messages were added since the last
// recorded move.
{ session_id, harness, unset? } -> { meta }

// session::set-draft — text and attachment ids; park (or clear) the session's unsent composer input,
// read back as SessionMeta.draft on get/list. Written at keystroke cadence,
// so deliberately event-SILENT and updated_at-NEUTRAL (a save never re-orders
// session::list). Empty / whitespace-only text clears.
{ session_id, draft? } -> { draft: string | null }

// session::set-status — calls session::on-status-changed; same status AND reason
// (and failure) is a no-op, while a reason-only change re-emits. reason is retained with
// working/done/error and cleared with idle; failure is kept with error only.
{ session_id, status, reason?, failure?: { code, resets_at_ms? } } -> { status, previous_status, failure_problem? }

// session::delete — removes meta + entries + leaf. Calls session::on-deleted.
// Unknown id => { deleted: false }, no event. Forks of this session survive.
{ session_id } -> { deleted: boolean }
```

### Messages

```typescript
// session::append — append ONE entry. Exactly one of `message` / `custom`.
// Parent defaults to the active leaf; appending ALWAYS moves the leaf to the
// new entry (also with an explicit parent_id — that starts a branch).
// IDEMPOTENT on entry_id: an existing id returns the existing entry, fires
// nothing, moves nothing. Calls session::on-message-added.
// sender: who sent `message` when no person at this chat did.
{ session_id, message?: AgentMessage, custom?: { custom_type, data },
  parent_id?, entry_id?, origin?, sender?: MessageSender }
  -> { entry_id, parent_id: string | null, timestamp }

// session::append-many — ordered batch, chained; one session::on-message-added
// call per entry, in order. NOT idempotent. Empty batch => session/empty_batch.
{ session_id, messages: AgentMessage[], parent_id?, origin? }
  -> { entry_ids: string[], last_entry_id }

// session::update-message — replace content (streaming deltas / edits).
// Each success increments revision (echoed on the event). With
// expected_revision set, a mismatch writes nothing, fires nothing, and
// returns { updated: false, revision: current }. details only for
// function_result / custom roles. usage and stop_reason only for
// assistant; stop_reason (the final write of a streamed reply) also clears
// the message's `streaming` flag, and streaming: true (the other writes of a
// stream) sets it again. A `streaming` message whose turn is no longer
// running was abandoned mid-stream. Message entries only; entry timestamp
// never changes (it stays the append time). timestamp, when set, replaces
// message.timestamp (the final write of a streamed reply stamps its end).
{ session_id, entry_id, content: ContentBlock[], details?, usage?, stop_reason?, streaming?, timestamp?, expected_revision?, origin? }
  -> { updated: boolean, revision }

// session::messages — the active path, oldest first (the parent chain IS
// the order). from_entry_id returns the chain root -> that entry instead.
// roles narrows to matching message roles (and drops custom entries even
// with include_custom). include_custom interleaves kind:"custom" entries at
// their path position; custom_types narrows them to those custom_types.
// include_image_data: false (default true) blanks the
// data of image blocks that carry an attachment_id (see Attachments).
// content: "usage" (default "full") keeps each message's shape but not its
// bulk: assistant content is only its function_call blocks (arguments: null),
// other roles' content is [] and details null, origin and sender are left out — what
// harness::metrics reads. kind:"custom" entries come back as stored.
// start_at opens the first page at the latest / first entry of a custom
// type (none on the path: the root) or at an entry (off the path: the
// root too, never an error), found over summaries with no body read; that
// page answers start_offset (path entries before it). Ignored with cursor
// or after_entry_id; an older session-manager ignores it and omits
// start_offset.
{ session_id, limit?, cursor?, after_entry_id?, roles?, from_entry_id?, include_custom?,
  custom_types?, include_image_data?, content?: "full" | "usage",
  start_at?: { latest_custom_type } | { first_custom_type } | { entry_id } }
  -> { messages: [{ entry_id, message?: AgentMessage,
                    custom?: { custom_type, data }, origin?, sender? }],
       next_cursor?, start_offset? }

// session::get-message — null when session or entry is unknown.
// include_image_data as for session::messages.
{ session_id, entry_id, include_image_data? } -> { entry: SessionEntry } | null
```

### Lazy reading (open a long session a page at a time)

`session::messages` is the exhaustive, oldest-first reader every consumer
already relies on and it is left exactly as is. A chat UI opening a session
wants the opposite: the newest few exchanges, older ones as the reader
scrolls up, and a run of 300 function calls arriving as "300 calls, here is the
last one" until someone clicks *show all*. Two read-time views give it that.
Nothing is removed from storage; every entry stays whole on disk and in
`session::messages`.

The unit of pagination is the **block**: one entry, or one whole **activity
run** — a maximal stretch of assistant messages that carry `function_call`
blocks, the `function_result` messages answering them, and the notification entries
the harness writes when an agent's observer fires (`origin.notification`,
an `observer_fired` record — `trigger_fired` in transcripts the 0.25 harness
wrote — or the harness's `e_fire_*` id family) that led the agent to them. A
page never cuts inside a block, so a page can never hold a call without its
result, or half of what the UI collapses as one group.

```typescript
// One item of either reader: session::messages' item shape plus `elided`.
type TailItem = { entry_id, message?: AgentMessage, custom?: { custom_type, data },
                  origin?, sender?, elided?: true };

// session::messages-tail — the newest page, then backwards. `limit` counts
// BLOCKS (default 50, clamped). before_entry_id = the oldest entry the caller
// holds (exclusive); until_entry_id widens the page back to the block
// holding that entry (deep links) and never narrows it. Either anchor off
// the active path => session/invalid_cursor (the leaf moved: reload from the
// top). include_custom defaults to TRUE here. Inside a run only the last
// function-calling assistant entry, the results answering ITS calls, and the
// notification entries come back whole; every other entry of the run is
// `elided: true`: text blocks kept, thinking dropped, function_call keeps
// id + function_id with arguments: {} (the harness's agent_call wrapper keeps
// its string function + description label, payload dropped), function_result keeps
// function_call_id + is_error with content: [] and details: null.
{ session_id, limit?, before_entry_id?, until_entry_id?, include_custom?, include_image_data? }
  -> { messages: TailItem[] /* oldest first */, has_more, oldest_entry_id? }

// session::messages-range — whole entries (never elided) for a span of the
// active path or a list of ids, in path order, paged by `limit` entries.
// Exactly one selector. An id nobody wrote => session/entry_not_found; one
// on another branch => session/invalid_cursor; a reversed span or no/both
// selectors => session/invalid_request.
{ session_id, from_entry_id, to_entry_id, limit?, cursor?, include_image_data? }
| { session_id, entry_ids: string[], limit?, cursor?, include_image_data? }
  -> { messages: TailItem[], next_cursor? }
```

The intended loop: open with `messages-tail { limit: 15 }`; on upward
scroll, `messages-tail { limit: 25, before_entry_id: oldest_entry_id }` while
`has_more`; on *show all* of a collapsed group, `messages-range` over the
group's first..last entry ids and replace the placeholders in place (same
entry ids, same call ids); for a call a renderer must draw even while
collapsed, `messages-range { entry_ids }`. Live `session::on-message-added`
events keep appending at the tail.

### Branching

```typescript
// session::fork — copy-on-fork: copies the root -> entry_id path (custom
// entries included) into a NEW session with fresh entry ids, structure
// preserved, revisions reset to 0, source metadata and kind copied, forked_from set,
// active leaf = the copy of entry_id. The compaction record's
// tail_start_entry_id and a message_order record's after/moved ids are
// rewritten to the copied entries' ids. Fully independent
// afterwards. Calls session::on-created (with forked_from). title defaults to the source's.
{ session_id, entry_id, title? } -> { session_id, meta }

// session::set-active-leaf — branch switch: the active path now ends here;
// subsequent appends chain from it. No event (the spec'd exception).
{ session_id, entry_id } -> { active_leaf }
```

### Attachments

The transcript never carries file bytes inline. A client stores the
original upload first, then embeds the returned `file` block in the
message's `content` (beside whatever text expansion the model reads);
readers resolve the block back to the bytes on demand. The harness hands
each `file` block to the model as an `<attachment>` text block naming
`session::read-attachment` (never the bytes). Uploading is event-silent and does
not touch `message_count` / `updated_at` — the attachment surfaces through
the message that references it. `session::delete` removes a session's
attachments; `session::fork` copies exactly the attachments the copied
path references, under the same ids and names, so no reference dangles.

No two files of a session share a name, open uploads included, so a message
can point at a file by it. A name is stored trimmed and in Unicode NFC, and
compared without case; a taken one is numbered before its extension
(`report-2.pdf`, `backup-2.tar.gz`, `notes-2`), and the answer carries the
name given: use that one, never the one sent. The store chooses it, so this
holds for files sent at once through a main and its bridges too (§8 says what
an older version leaves possible). Attachments stored before this keep
theirs, and one whose metadata does not read is passed over.

```typescript
type AttachmentMeta = { attachment_id, session_id, name, mime, size, sha256, created_at };

// session::put-attachment — data is standard (padded) base64. Decoded size
// above the configured max_attachment_bytes => session/attachment_too_large;
// bad base64 or a blank name => session/invalid_request. A blank mime is
// stored as application/octet-stream. No event.
{ session_id, name, mime, data }
  -> { attachment: AttachmentMeta, block: { type: "file", attachment_id, name, mime, size } }

// session::upload-start — a file too large for one message, in parts. size
// (the whole file's) above the configured max_upload_bytes (209715200, 200 MiB,
// by default) => session/attachment_too_large; 32 uploads open in the session
// or 128 in all => session/too_many_uploads. name is final and reserved.
// expires_at: 24 hours after the last byte (epoch ms). No event.
//
// client_key — always send one: 1 to 128 bytes of the client's own, a new one
// (a UUID) each time a file is picked, kept until the file is in a message.
// Sent again with the same name, mime and size, in the same session, it answers
// the upload that is there, with what it has received, after a restart too:
//   - open: go on from received;
//   - finished (for 24 hours): received is size, so only upload-finish is left,
//     and it answers the attachment there is: a lost answer never makes a
//     second copy of the file;
//   - aborted, expired, refused by its sha256, or finished and its attachment
//     deleted since: there is nothing to go on with, and a new upload opens.
// With another name, mime or size => session/invalid_request.
{ session_id, name, mime, size, client_key? }
  -> { upload_id, name, chunk_bytes, received, expires_at }

// session::upload-chunk — at most chunk_bytes (8388608) decoded, from offset =
// the received last answered. Bytes already held are answered again without
// effect; any other offset => session/upload_offset_mismatch, whose message
// ends in "send from offset <received>".
{ session_id, upload_id, offset, data } -> { received, expires_at }

// session::upload-status — where to go on after a dropped connection.
{ session_id, upload_id } -> { received, expires_at }

// session::upload-finish — the attachment, answered as put-attachment does,
// and again when sent again (for 24 hours). Missing bytes =>
// session/upload_incomplete, and the upload stays open; another sha256 =>
// session/upload_checksum_mismatch, and it is removed.
{ session_id, upload_id, sha256? } -> { attachment: AttachmentMeta, block }

// session::upload-abort — aborted: false when it is not open.
{ session_id, upload_id } -> { aborted: boolean }

// session::get-attachment — null when session or attachment is unknown.
// include_data: false (default true) is a metadata-only read (data: null).
// offset and/or length (at most 8388608, the default) read a piece, shorter at
// the end of the file and empty past it; the answer then has offset. Without
// them the file comes whole, and one above 47 MiB, which the engine could not
// carry, is session/attachment_too_large. (The browser and mobile SDKs take
// messages of 16 MiB: read a file above 12 MiB in pieces there.)
{ session_id, attachment_id, include_data?, offset?, length? }
  -> { attachment: AttachmentMeta, data: string | null, offset?: number } | null

// session::list-attachments — oldest first.
{ session_id } -> { attachments: AttachmentMeta[] }

// session::delete-attachment — remove one attachment no transcript entry
// references (a chip removed from the composer); a referenced one is
// session/attachment_in_use. Also dropped from the parked draft. No event;
// deleted: false when already absent.
{ session_id, attachment_id } -> { deleted: boolean }

// session::read-attachment — the agent's read, by attachment id alone
// (session_id optional). kind from the mime and the extension: pdf, then an
// office document, then markup (svg/html/xml, read as text), then an image,
// then text; anything else binary, and text that is not UTF-8 is binary.
// text and document (the markdown document::to-markdown makes of it): the
// character window [offset, offset + max_chars) (max_chars default 20000, at
// most 100000), next_offset null at the end. A document's how_to_read names
// the embedded images its text leaves out; without text it says so, or gives
// the converter's reason (or compose::add for the document worker), with the
// save call. Every other kind: how_to_read, the exact fp::pipe calls (from
// session::get-attachment, so the bytes stay worker-side) that convert it with
// pdf::to-markdown or save a copy through shell::exec in a temporary folder
// outside the working folder and print its path, or the worker to install when
// the engine lacks one. A file above 47 MiB is not converted; how_to_read then
// saves it with a series of calls, four parts of 8 MiB each. null when unknown.
{ attachment_id, session_id?, offset?, max_chars? }
  -> { attachment: AttachmentMeta, kind: "text" | "image" | "pdf" | "document" | "binary",
       text: string | null, offset: number, next_offset: number | null,
       total_chars: number | null, truncated: boolean, how_to_read: string | null } | null
```

Attachment ids are store-generated and unique per upload, but a fork copies
an attachment under the same id, so a lookup by id alone (`read-attachment`,
the `@attachment` mention's get) answers from the first session that holds it
— the bytes are identical — unless `session_id` names one of the holders.
The fs store answers it from an index (attachment id → sessions) built by one
walk of `attachments/` on first use and kept by every write and delete; a
bridged instance walks the main's sessions per lookup.

The `@attachment(id="a_…")` chat mention is session-manager's second
provider: `session::attachments::mention::search` (only the asking chat's
files, `context.session_id`; nothing without it; newest first, then exact
name, prefix, word prefix, substring) and `session::attachments::mention::get`
(`label` the name, `hint` the size, `fields` Type / Size / Added, `summary`
`Attachment "report.pdf" · application/pdf · 1.2 MB`, `data` `{ session_id,
name, mime, size, created_at }`, no `open`; `null` for an unknown id). Both are
internal and denied to agents; the descriptor's details call is
`session::read-attachment`.

The composer's unsent chips ride on the draft: `session::set-draft` takes
`attachment_ids?` (uploaded beforehand; omitted = unchanged, `[]` = clear,
unknown id = `session/invalid_request`) and the resolved metadata reads back
as `SessionMeta.draft_attachments`, so a reload rebuilds the chips and
fetches the bytes with `session::get-attachment`. Forks never inherit the
draft or its attachments.

Images are the one kind of attachment that also travels inline: the model
needs an `image` block, so the writer sends one AND stores the original with
`session::put-attachment`, linking the two through `image.attachment_id`.
That link is what lets a transcript reader skip the bytes: `session::messages`
/ `session::get-message` with `include_image_data: false` return linked
images as `{ type: "image", mime, data: "", attachment_id }` and the reader
fetches each one with `session::get-attachment` when it is actually shown.
Unlinked images (no stored original) are always returned inline; the default
(`true`) returns everything inline, so model-bound readers see no change. A
linked image counts as a reference exactly like a `file` block: `fork`
copies its original and `delete-attachment` refuses it.

## 5. Reactive integration

### The seven event functions

Every mutation calls the event function for what changed. Each one is
private (only session-manager calls it) and its handler returns the event it
is called with, so an observer receives the event. Observe one with a handler
function and filters:

```typescript
iii.registerFunction("ui::on-message-updated", async (evt) => render(evt));
iii.observe(
  {
    function_id: "session::on-message-updated",
    filters: {
      "input.session_id": { $eq: "s_123" },
      "input.message.role": { $in: ["assistant"] },
    },
    capture: ["output"], // the target reads the event at payload.output
  },
  "ui::on-message-updated",
);
```

The functions take no args: an observer that passes args gets
`INVALID_ARGS`. session-manager calls a function only while something
observes it, and iii delivers each call to every observer whose filters
match.

| Function | Called when | Filter on | Event |
|---|---|---|---|
| `session::on-created` | create / ensure-created / fork | `input.session_id`, `input.session_metadata.<key>` | `{ session_id, title, description, status, forked_from?, harness?, earlier_harnesses?, created_at, session_metadata? }` |
| `session::on-message-added` | an entry was appended | `input.session_id`, `input.message.role`, `input.session_metadata.<key>` | `{ session_id, entry_id, parent_id, message?, custom?, origin?, sender?, timestamp, session_metadata? }` |
| `session::on-message-updated` | a message's content changed | `input.session_id`, `input.message.role`, `input.session_metadata.<key>` | `{ session_id, entry_id, message, revision, origin?, timestamp, session_metadata? }` |
| `session::on-status-changed` | status (or its reason or failure) actually changed | `input.session_id`, `input.session_metadata.<key>` | `{ session_id, status, previous_status, status_reason?, status_failure?, status_since?, timestamp, session_metadata? }` |
| `session::on-meta-updated` | title/description/metadata or harness changed | `input.session_id`, `input.session_metadata.<key>` | `{ session_id, title, description, metadata?, harness?, earlier_harnesses?, timestamp, session_metadata? }` |
| `session::on-settled-changed` | a conversation counts as settled (marked, and nothing in it works), or as open again | `input.session_id`, `input.settled`, `input.session_metadata.<key>` | `{ session_id, settled, by?, timestamp, session_metadata? }` |
| `session::on-deleted` | session removed | `input.session_id`, `input.session_metadata.<key>` | `{ session_id, timestamp, session_metadata? }` |

Filters (iii's filter language; every clause must hold):

- `input.session_id` — `{ $eq: "s_123" }` for one session.
- `input.message.role` — `{ $in: ["assistant"] }`: the event's message role
  must be in the list. Custom *entries* carry `custom` and no `message`, so
  they never match; `{ $in: ["custom"] }` matches custom *messages* only.
- `input.session_metadata.<key>` — `session_metadata` is the session's
  `metadata` as of the mutation, omitted when the session has none. The
  tenancy filter: observe with `{ "input.session_metadata.owner": { $eq: "u_1" } }`
  and you only ever see that owner's sessions — including
  `session::on-deleted` events (the metadata as of deletion) and
  `session::on-meta-updated` events (the post-update metadata). `$eq` is
  deep JSON equality; use one clause per key.
- An observer with no filters receives every event of the function.

### Delivery semantics — what you must build for

- **Fire-and-forget and unordered.** Never rely on arrival order or
  exactly-once: an event can be lost, and a store reload replays the
  current state, so the same entry can arrive again.
- Reconcile **message content** by `revision`: events carry full message
  snapshots; keep the highest revision per `entry_id`, drop the rest.
- Reconcile **transcript order** by `parent_id` chains (or just re-fetch
  `session::messages`), never by event arrival or timestamps.
- Events are best-effort: a delivered mutation is durable even if its event
  is lost. Recovery is always a read-back (`messages` + `get`), then resume
  live updates.
- `origin` is echoed verbatim from the writer (`{ turn_id: ... }` from the
  harness) — use it to correlate events to the work that caused them.

## 6. Error contract

| Code | Meaning / typical cause |
|---|---|
| `session/not_found` | Unknown `session_id` on any mutation or path-read. |
| `session/entry_not_found` | Unknown `entry_id` (`update_message`, `fork`, `set_active_leaf`, `messages.from_entry_id`). |
| `session/parent_not_found` | Explicit `parent_id` does not exist in the session. |
| `session/invalid_entry_kind` | `update_message` on a `kind:"custom"` entry. |
| `session/details_not_supported` | `details` supplied for a role without details (user/assistant). |
| `session/empty_batch` | `append_many` with `[]`. |
| `session/invalid_cursor` | Malformed cursor, cursor for a different order, or cursor entry no longer on the requested path. |
| `session/attachment_too_large` | Above `max_attachment_bytes` (`put-attachment`) or `max_upload_bytes` (`upload-start`, `upload-chunk`), or read whole above 47 MiB (`get-attachment`: use `offset` / `length`). |
| `session/attachment_in_use` | `delete-attachment` of a file a transcript entry references. |
| `session/upload_not_found` | No such open upload: finished, aborted, idle for over 24 hours, or its session deleted. Start again. |
| `session/upload_offset_mismatch` | The chunk is neither the next one nor already held. The message says how much is; so does `upload-status`. |
| `session/upload_incomplete` | `upload-finish` before the last byte. Send the rest. |
| `session/upload_checksum_mismatch` | The bytes received are not the ones hashed. Start again. |
| `session/too_many_uploads` | 32 uploads open in the session, or 128 in all. |
| `session/uploads_unavailable` | A bridged instance whose main is older than uploads in parts. |
| `session/invalid_request` | Shape violations beyond serde (e.g. both/neither of `message`/`custom`; empty `ensure` id; an `upload-start` whose `client_key` is another file's). |
| `session/conflict` | `groups::save` with a `revision` that is not the group's: it changed meanwhile, read it again. |
| `session/storage` | Backend failure (disk error; bridge main unreachable). Retryable. |

Not errors: `get` / `get_message` return `null` for unknown ids;
`update_message` revision mismatch returns `{ updated: false, revision }`;
`delete` of an unknown session returns `{ deleted: false }`.

## 7. Canonical patterns

### Streaming a turn (the driver loop)

```mermaid
sequenceDiagram
  participant UI as consumer (observes once)
  participant D as driver (harness)
  participant S as session-manager
  D->>S: session::create / ensure
  S-->>UI: session::on-created
  D->>S: append (user message, entry_id = idempotency key)
  S-->>UI: on-message-added (user)
  D->>S: set_status working
  S-->>UI: on-status-changed (working)
  D->>S: append (assistant message, empty content)
  S-->>UI: on-message-added (assistant)
  loop tokens arrive (batch/throttle as you like)
    D->>S: update_message (full content so far)
    S-->>UI: on-message-updated (revision n)
  end
  D->>S: set_status done
  S-->>UI: on-status-changed (done)
```

The consumer renders the growing assistant message from
`session::on-message-updated` snapshots (highest revision wins) and drives
its spinner purely from `session::on-status-changed`.

### Surviving redelivery (durable writers)

If your write path can run twice (queue retries, webhook redelivery), use
`session::append` with a deterministic `entry_id` (e.g.
`"<turn_id>-user"`, a platform update id). Replays return the original
entry and fire nothing — no duplicate transcript rows, no duplicate events.
`append_many` is *not* idempotent; avoid it on redeliverable paths. For
concurrent edits to one entry, use `expected_revision` and treat
`updated: false` as "re-read and retry".

### Multi-tenancy

Put the tenancy keys in `metadata` at create/ensure time
(`{ owner, channel, ... }`), filter `session::list` (`metadata`) and every
observer (`input.session_metadata.<key>`) with the same keys, and remember
`set_meta` **replaces** metadata —
writers must send the full object, not a delta.

### Branching and what-if exploration

Same-session alternative: `set_active_leaf` to an earlier entry, then append
— a sibling branch becomes the active path; the old branch stays readable
(`messages.from_entry_id` shows any branch). Cross-session alternative:
`fork` at an entry for a fully independent copy (UIs can group by
`forked_from`). Deleting the source never touches forks.

### Bookkeeping records (the compaction pattern)

Persist non-message state on the path as custom entries:
`append { custom: { custom_type: "compaction", data: { summary, tail_start_entry_id, ... } } }`.
Read them back with `messages { include_custom: true }` and scan for the
latest record of your type. They don't pollute `message_count`, role
filters, or default reads.

## 8. Deployment topologies

**Single instance (`adapter name: fs`)** — the default. One worker, one
`data_dir`, one JSONL file per session. Everything in §4–§7 applies as-is.

**Bridge (`adapter name: bridge`)** — several iii instances share one
conversation store:

```mermaid
flowchart LR
  appA[consumers on engine A] --> smA["session-manager A (bridge)"]
  appB[consumers on engine B] --> smB["session-manager B (bridge)"]
  appM[consumers on main engine] --> smM["session-manager MAIN (fs)"]
  smA -->|"session::store::* + publish-events"| smM
  smB -->|"session::store::* + publish-events"| smM
  smM -->|"observed session::store::on-events"| smA
  smM -->|"observed session::store::on-events"| smB
```

What integrators must know (the API does not change):

- Call your **local** `session::*` functions and observe your **local**
  `session::on-*` functions, regardless of topology. Identical surface
  everywhere.
- The main is the single fan-out point: a mutation made on any instance
  calls **every** instance's event functions (originator included) once,
  and each engine applies its own observers' filters. A bridged originator's
  own observers receive events after the round trip through the main — the
  same delivery contract, slightly higher latency.
- If the main is unreachable, bridged **mutations fail** with
  `session/storage` (reads too). Treat as retryable.
- `session::store::*` (the raw protocol the bridge rides on, fs-mode
  instances only) is deployment plumbing: never call it from app code, and
  deny it to agents — it bypasses every invariant (idempotency, counts,
  events).
- The main names every file, in one step with the write that takes the name:
  of files sent at once through any number of instances, no two of a session
  get the same name. That needs this version on both sides:
  - **An older bridge** decides the name of its files itself, without looking
    at the others, and cannot be told another one. Its file keeps the name it
    was sent with, so it can repeat the name of a file or of an open upload the
    session has already. Files stored later through an updated instance are
    numbered around it.
  - **An older main** names nothing. An updated bridge numbers from a listing
    it takes just before the write, so two files can still get one name when
    another instance stores one in between; the main's own files, and those
    of an older bridge, are not numbered at all. Uploads in parts are refused
    (`session/uploads_unavailable`).

  Update the main first, then the bridges.

## 9. Boundaries

session-manager does **not**:

- run agent logic, call LLMs, or build context (context-manager's job);
- compact or summarise history (it stores the compaction *record*, written
  by the harness);
- export/render transcripts;
- authenticate callers or enforce tenancy — `metadata` is a filtering hook;
  access control lives in deployment permissions;
- cascade deletes to forks or sub-agent child sessions (walk
  `forked_from` / your own linkage metadata if you need that);
- guarantee event delivery — durable state is the store; events are the
  live view.

## 10. Notes for the harness

The integration the spec was designed around:

- **Turn loop**: `ensure`/`create` → append user message (idempotent
  `entry_id` from your durable step id) → `set_status working` → append empty
  assistant message → `update_message` per delta batch → append
  `function_result` messages as calls resolve → `set_status done` /
  `error` + `reason`. Set `origin: { turn_id }` on every append/update so
  consumers can stitch events to turns.
- **Redelivered steps are safe** only via `append` + `entry_id` (§7). That
  idempotency is the contract your durability model leans on.
- **Context loading**: `messages { include_custom: true }` and scan for the
  latest `custom_type: "compaction"` entry to find the summary + tail start;
  message entries from there onward are the candidate window.
- **Sub-agent linkage** is a metadata convention, not API:
  `metadata: { parent_session_id, parent_turn_id, function_call_id, depth }`
  on the child session; reconstruct the tree with `list { metadata }`
  filters; render a child live by observing `session::on-message-updated`
  with a filter on `input.session_metadata.parent_session_id`.
- **Status is yours**: only the driver flips it; same-status calls are
  no-ops, so blind `set_status working` at turn start is safe.
- **Agent exposure**: deny all mutations, `session::store::*`, and the
  internal `session::on-config-change` hook to in-run agents; reads are
  tenancy-sensitive (see the spec's Agent exposure table).
