# session-manager internals

Maintainer documentation. Everything here describes the implementation as it
is; the consumer-facing contract lives in [integration.md](integration.md).
Spec of record: [tech-specs/2026-06-agentic/session-manager.md](../../tech-specs/2026-06-agentic/session-manager.md).

## 1. Crate layout

One cargo crate, one `[[bin]]`, plus a `[lib]` so tests drive production code
in-process.

| Path | Responsibility |
|---|---|
| [src/main.rs](../src/main.rs) | Boot: CLI (`--config` seed, `--url`, `--manifest`), engine connection, configuration register/fetch (**fatal** on an invalid bridge `config`), builds the initial `SessionRuntime` via `build_runtime` and wraps it in the hot-swappable `AppState`, registration order (event functions + store protocol + 40 functions + `session::tool-output::on-night` + `session::on-config-change` with its `configuration::on-updated` observer + `session::config-status`), then the nightly clean-up if switched on and the sweep of idle uploads, Ctrl+C shutdown (the bridge relay's observer and the remote connection too when a bridge runtime is live). |
| [src/config.rs](../src/config.rs) | `WorkerConfig { adapter, default_list_limit, max_list_limit, max_attachment_bytes, max_upload_bytes, search_cache_mb }` with serde + `schemars::JsonSchema`. `adapter` is an adjacently tagged enum `StorageAdapter` (`name` + `config`, `rename_all = "snake_case"`) → `Fs(FsBackendConfig)` / `Bridge(BridgeBackendConfig)`, each `config` a typed `deny_unknown_fields` struct; `schemars` emits a `oneOf` so the console shows a variant picker plus the selected adapter's fields. `resolve_adapter()` returns the typed selection; bridge `url` is required at parse time. `~/` expansion for `data_dir`; `${VAR}` seed expansion; `json_schema()` / `to_json` / `from_json` / `from_file`; `boot_signature()` = the `adapter` half, compared on reload to decide rebuild-vs-tune. |
| [src/configuration.rs](../src/configuration.rs) | Integration with the `configuration` worker: `register_config` (schema + seed), `fetch_config`, the hot-swappable `AppState` (live `SessionRuntime` + reload lock + `ReloadStatus`), `apply_runtime` / `reload_serialized` (build a candidate then swap; last-good on failure), `register_config_observer` (registers `session::on-config-change` and observes `configuration::on-updated` with it, filtered to this entry's `configuration:updated` events), `register_config_status` (`session::config-status`), `ConfigCell` (per-call list-limit snapshot). |
| [src/runtime.rs](../src/runtime.rs) | `SessionRuntime` (store + service + sink + local emitter + `AdapterMode` + optional bridge remote and relay; `close_bridge` retires both), `SessionBuildContext`, `build_runtime` (constructs the runtime for an adapter; pure, so the reload path builds a candidate and only swaps on success). |
| [src/resync.rs](../src/resync.rs) | `resync_observers`: after an adapter swap, replays the new store's state (`session::on-created` + per-entry `session::on-message-added` / `session::on-message-updated`) through the local emitter and calls `session::on-deleted` for vanished sessions, so observers stay real-time without a refetch. It builds only the events the emitter wants (`Emitter::wants`), reads entries only while a message event is wanted, and reads nothing when no event is. |
| [src/reading.rs](../src/reading.rs) | What an attachment is and how an agent reads it: `AttachmentKind` (the ADE's order: pdf, office document, markup as text, image, text, else binary; non-UTF-8 text is binary), the text window (`WindowScan`: a file read a piece at a time), `human_size`, the notes on an office document (`document_note`, `unconverted`), and `how_to_read`, the `fp::pipe` recipes (`pdf::to-markdown`, saving a copy in a temporary folder through `shell::exec`, in parts when one message cannot carry the file) for the functions the engine has. Pure, unit-tested. |
| [src/names.rs](../src/names.rs) | `unique_name`: an attachment's name, numbered when the session has it. Pure, unit-tested. |
| [src/manifest.rs](../src/manifest.rs) | `--manifest` JSON for the registry publish pipeline; `default_config` mirrors `WorkerConfig::default()`. |
| [src/types.rs](../src/types.rs) | Wire contracts: `Role`, `ContentBlock` (5 variants), `AgentMessage` (4 roles), `SessionEntry` (message/custom envelope), `SessionMeta`, `SessionStatus`, `CustomPayload`, `ArchivedFilter`, `SessionSize`, `metadata_matches` (subset-equality helper for `session::list`). All serde + `schemars::JsonSchema`; serde tags keep the JSON byte-compatible with the spec's TypeScript. |
| [src/archive.rs](../src/archive.rs) | Archived conversations and tree sizes, over the metas one call loaded: `archived_at` / `is_child` / `keep_archived_at` (`set-meta` keeps the stored mark), `Forest` (parents through `parent_session_id`, else `side_chat_of`; `lineage` and `archived_ids`, each walk cycle-guarded and memoised), `tree_members` (children indexed by parent once per call, walked down from the targets only) + `tree_sizes` (each target's tree and the union, from one `stored_sizes` call). Pure, unit-tested. |
| [src/cleanup.rs](../src/cleanup.rs) | Which old tool results may lose their output, for `session::tool-output::report` and the nightly pass: `skip_reason` (chats in use), `Plan` (one chat, from its index: compaction boundary, idle age, last turns, shared branches) and `Plan::judge` (one result: failed, pictures and other bytes, small). `cut_output` ([cut_form.rs](../src/cleanup/cut_form.rs)) makes the form of a result without its output (see [integration.md](integration.md) §3). Where the last turns start is read from the `origin` of the entries around the newest user messages ([turns.rs](../src/cleanup/turns.rs)). Only functions listed in [readers.rs](../src/cleanup/readers.rs) may lose output; the report says what stays for that reason alone. When a rule cannot tell, the result stays. `Waiting` ([waiting.rs](../src/cleanup/waiting.rs)) asks the harness and the approval gate which chats wait for a person; the rest is pure. Unit-tested. |
| [src/nightly.rs](../src/nightly.rs) | The [switch record](../src/nightly/switch.rs), schedule and `cron::on-tick` observer. The [switch handlers](../src/functions/tool_output_deletion.rs) use the counts from the [report](../src/functions/tool_output_report.rs). See section 5.6. |
| [src/service/delete_output.rs](../src/service/delete_output.rs) | The pass that deletes, the only code that does: every reason to do nothing (`Stop`) and the second look before each write. See §5.6. |
| [src/error.rs](../src/error.rs) | `SessionError` — every variant renders as `code: message` with a stable `session/*` code; `From<SessionError> for Error` puts that string on the bus. |
| [src/store/mod.rs](../src/store/mod.rs) | `SessionStore` trait (`attachment_owners` with a scanning default, `add_attachment` naming a new file, the uploads in parts with defaults that take none; `stored_sizes` stats a session's log and attachment files) + `StoredSize` + `StoreError` (maps to `session/storage`). |
| [src/store/fs.rs](../src/store/fs.rs) | Filesystem backend (JSONL per session). |
| [src/trim_timer.rs](../src/trim_timer.rs) | The timer that alone starts the trims of the fs backend, on the live runtime's store (§5.2). |
| [src/store/uploads.rs](../src/store/uploads.rs) | The uploads in parts the fs backend stages on disk, and the one place a session's file gets its name. |
| [src/store/bridge.rs](../src/store/bridge.rs) | Bridge backend (defers to a main instance's `session::store::*`). |
| [src/service.rs](../src/service.rs) | **All domain logic.** Per-session locks, id/clock injection, cursors, active-path walks, fork copying. Returns `(response, Vec<EmittableEvent>)` to handlers. The nightly pass uses the runtime sink under the lock. |
| [src/service/uploads.rs](../src/service/uploads.rs) | The `session::upload-*` operations: what a request may ask, and what each refusal says. |
| [src/events.rs](../src/events.rs) | The six private event functions (`register_event_functions`), their event payloads and `WithSessionMetadata`, `Emitter` (calls a function only while it is observed), `EventDeliverer` / `IiiDeliverer`, `EventEnvelope`, `EventSink` (`Emitter` / `RemotePublisher`), the internal `session::store::on-events` feed, `attach_bridge_relay` / `BridgeRelay`. |
| [src/functions/mod.rs](../src/functions/mod.rs) | `Deps { service, sink }` built per call from the live `AppState` runtime (so a hot-reload is picked up without re-registering), generic typed registration helper, `register_all` (the 40 `session::*` functions; `session::read-attachment`'s handler also holds an `EngineBus`: `document::to-markdown` for an office document, `engine::functions::info` per recipe function). |
| [src/functions/<verb>.rs](../src/functions) | One file per function: request/response structs (serde + JsonSchema, doc comments become schema descriptions) and a thin `pub async fn handle(deps, req)` = service call + `sink.publish_all(events)`. |
| [src/functions/store_protocol.rs](../src/functions/store_protocol.rs) | The internal `session::store::*` protocol (27 raw store functions, `stored-sizes` among them, + `publish_events`). Registered unconditionally but mode-gated per call: served only while in fs mode, so it follows adapter hot-reloads (bridge mode rejects). |
| [tests/](../tests) | Cucumber BDD (`tests/bdd.rs`, `harness = false`) + `tests/manifest.rs` subprocess test. See §10. |

Request handlers pass mutations to the service and publish the events it
returns. The nightly pass takes the same sink directly so that it can
publish each chat's changes before releasing its lock.

## 2. Request lifecycle

```mermaid
flowchart LR
  bus[engine bus] -->|"typed request (serde rejects malformed)"| handler["functions::&lt;verb&gt;::handle"]
  handler --> svc["SessionService::&lt;verb&gt;"]
  svc -->|"lock_session(id) for mutations"| locks[per-session tokio::Mutex]
  svc --> store[SessionStore impl]
  svc -->|"(response, Vec&lt;EmittableEvent&gt;)"| handler
  handler -->|publish_all| sink[EventSink]
  handler -->|response or SessionError| bus
```

- Input validation is two-layered: serde shape validation at the boundary
  (wrong types / unknown enum values fail before any logic), then business
  validation in the service (`session/not_found`, `session/parent_not_found`, ...).
- The service returns events; the handler publishes them **after** the
  mutation succeeded. Event delivery is fire-and-forget — a failed delivery
  never fails the mutation.

## 3. Domain model and hard invariants

State per session (logical model, independent of backend):

- `SessionMeta` — `session_id`, `title`, `description`, `status`
  (idle/working/done/error), optional `status_reason`, `kind`
  (user/automation/e2e — who the session is for, set at creation, copied by
  `fork`, never changed afterwards; absent in pre-`kind` records, which read
  back as `user`), optional `harness` (the worker name of the loop that runs
  it, set at creation, changed only by `session::set-harness`, copied by
  `fork`; absent reads as `metadata.agent`, else `iii`), optional
  `earlier_harnesses` (the harnesses that ran it before, written only by
  `session::set-harness` in the same record, copied by `fork`), optional app
  `metadata` (the tenancy hook), optional
  `forked_from`, optional `draft` (unsent composer input, written only by the
  event-silent `session::set-draft`), `created_at`, `updated_at`,
  `message_count`.
- Entries — `SessionEntry::Message { id, parent_id, timestamp, revision, origin, message }`
  or `SessionEntry::Custom { ..., custom_type, data }`.
- Active leaf — entry id the active path ends at.

Invariants the service maintains (each is pinned by BDD scenarios; breaking
one is a regression even if all types still line up):

1. **The parent chain is the order.** `session::messages` walks leaf→root and
   reverses. Timestamps are informational only.
2. **Appends move the active leaf** — always, including appends with an
   explicit `parent_id` (that is how a branch becomes the active path).
3. **Idempotent append:** appending an `entry_id` that already exists is a
   complete no-op — returns the existing entry's `(entry_id, parent_id,
   timestamp)`, fires nothing, does **not** move the leaf, does not bump
   `message_count`. This is what makes the harness's redelivered queue steps
   safe.
4. **`message_count` counts `kind: "message"` entries only.** Custom entries
   are bookkeeping and never counted.
5. **Revisions are per-entry monotonic from 0**; only `update_message`
   increments them. `expected_revision` mismatch writes nothing, fires
   nothing, returns `{ updated: false, revision }`.
6. **Entry timestamps never change after creation** (they anchor history);
   event timestamps are the mutation time. `meta.updated_at` bumps on every
   mutation of the session.
7. **`set_status` is spec-strict:** same status AND same stored reason ⇒ no
   write, no event. A reason change alone re-emits (live phase detail within
   one `working` stretch). `status_reason` is stored with `error` (failure
   cause), `working` (phase detail), and `done` (terminal detail such as a
   user stop); `idle` clears it.
8. **`set_meta` replaces `metadata` wholesale** when supplied (it is the
   tenancy hook; merging would leak stale keys). An all-`None` request is a
   silent no-op.
9. **Fork is copy-on-fork:** the root→`entry_id` path (including custom
   entries) is copied with fresh ids, structure preserved, revisions reset to
   0, original timestamps kept, source `metadata` copied (tenancy follows),
   `forked_from` set, new active leaf = copy of the fork point. After the
   fork the two sessions share nothing — deleting one never affects the other.
10. **Delete removes everything** (entries, leaf pointer, meta) and is a
    `{ deleted: false }` no-op without an event for unknown ids. A
    `session::on-deleted` observer's `input.session_metadata.<key>` filter is
    evaluated against the meta **as of deletion** (the row is already gone
    when the event lands).
11. **Reads return null, mutations throw.** `get` / `get_message` return
    `null` for unknown ids; every mutating function and path-read
    (`messages`, `fork`, `set_active_leaf`, ...) rejects with `session/not_found`
    / `session/entry_not_found`.
12. **Exactly one of `message` / `custom` per append.** A custom-entry append
    calls `session::on-message-added` with a `custom` field and no `message`,
    so a filter on `input.message.role` (for example
    `{ "input.message.role": { "$in": ["assistant"] } }`) never matches it.

Cursors (both `list` and `messages`): opaque base64(JSON). The list cursor
embeds `(order_tag, sort_key, session_id)` and is **bound to the order it was
issued for** (`session/invalid_cursor` on mismatch); ties break by id so
pagination is gapless under identical timestamps. The messages cursor is the
last returned entry id, resolved against the (filtered) active path. Limits
clamp to `[1, max_list_limit]`, default `default_list_limit`. A first page's
`start_at` is resolved on the unfiltered path over the entry summaries (custom
type and id are in the index), then the page opens at the first filtered entry
at or after it; only that page's bodies are read.

## 4. Concurrency and determinism

- **Per-session async locks** (`Mutex<HashMap<session_id, Arc<tokio::Mutex<()>>>>`
  in the service): every mutation takes the session's lock, so
  read-modify-write invariants (leaf, counts, revisions, idempotency checks)
  hold. Reads take no lock. Lock entries are never removed (a few dozen bytes
  per touched session per process lifetime) — removing them would allow two
  waiters to serialize on different locks.
- **Single-writer assumption:** one session-manager instance is the only
  writer of its store. In bridge topologies the *main* is the storage owner
  but each bridged instance serializes only its own sessions — deployments
  must not point two writers at the same sessions concurrently (last-write-wins
  at the store level, `expected_revision` is the consumer-visible guard).
- **Injected `IdGen` + `Clock`** (`service.rs` traits): production uses
  `s_<uuid>` / `e_<uuid>` and system time; tests inject sequential ids
  (`s_001`, `e_001`, ...) and a manually-advanced clock so feature files
  assert exact values. Any new service logic must get time/ids from these,
  never from `SystemTime`/`Uuid` directly.

## 5. Storage layer

### 5.1 The trait

`SessionStore` is deliberately dumb — store/fetch only, no ordering or
counting rules:

```text
get_meta / put_meta / delete_meta / list_metas
get_entry / put_entry / list_entries / delete_entries
get_active_leaf / set_active_leaf / delete_active_leaf
put_attachment / get_attachment / list_attachments / delete_attachment / delete_attachments
attachment_owners        (default: walk every session's attachments)
add_attachment           (default: list, number the name, put: not one step)
get_attachment_up_to / read_attachment / copy_attachment
                         (default: the whole file through memory)
create_upload / list_uploads / append_upload / finish_upload / delete_upload / delete_idle_uploads
                         (default: a store that takes no uploads in parts)
```

`list_*` return values carry their identity inline (`meta.session_id`,
`entry.id`) — no backend is required to return keys. `StoreError` surfaces to
callers as `session/storage`.

### 5.2 FsStore (default)

One append-only JSONL file per session:
`<data_dir>/<encoded_session_id>.jsonl`.

Record per line, discriminated by `type`:

```json
{"type":"meta","meta":{ ...SessionMeta }}
{"type":"entry","entry":{ ...SessionEntry }}
{"type":"leaf","entry_id":"e_..."}
```

- **Append-only writes.** Every mutation appends one line — meta rewrites,
  entry writes *and* updates (full snapshot at the new revision), leaf moves.
  Replay is last-wins per key (last meta, last record per entry id, last
  leaf). Streaming a long reply therefore appends one entry record per
  update; the superseded ones go when the file is trimmed.
- **Trims.** A timer looks at the folder every 30 seconds (`trim_timer.rs`), so
  no read or write of a session starts a trim. A file holding at least 16 MiB of
  superseded lines, and more of them than live ones, is rewritten without them
  on the blocking pool, one file at a time. A look takes the lengths of the
  files and reads one of 16 MiB or more only when its length changed since the
  last look, or asks the index when the session is cached. It caches nothing,
  and the next one waits for it to end. Without a connection to the engine there
  is no look, and no swap: another worker may have taken over the folder.
- **The index of a trim.** A file that is not cached is read off the cache lock,
  so an append can overlap that read. The index ends at the first line without a
  newline, which may be half written, and all after it is copied as it is. It
  counts only when no write of this process came in between: once the session is
  cached, the cached index is taken, and after an eviction the file waits for
  the next look.
- **The swap.** The live lines go to
  `<encoded_session_id>.jsonl.trim` without the cache lock; lines appended
  meanwhile are copied after them, and the file is renamed into place under
  the lock. All but the last few lines are synced before the rename, those
  right after it. A rewrite or a delete in between drops the copy; a failed
  trim leaves the file as it is and is tried again 16 MiB later. A shutdown,
  and an adapter change to another folder or to a bridge, retire the store,
  which ends its trims. A file with a whole line the index lacks (a record of
  another version, or a write of another process) is not trimmed until a replay
  reads every line, and entries and the meta keep fields this version does not
  know.
  The new file gets the owner, group and mode of the old one; where the worker
  may not set them, there is no trim. Access lists beyond the mode are not
  copied.
- **One cache per folder.** After an adapter change the old store finishes its
  requests while a new one may be on the same folder, under another spelling of
  its path. `FsStore::open` gives all stores of the process on one folder the
  same cache, with its lock and its index. Every append, trim and delete, and
  the last step of the nightly pass (§5.6), is made under that lock, so none
  works from an index that another store has made stale. This does not reach
  another process on the same folder, nor the same folder mounted twice.
- **Leftover copies.** The first store a process opens on a folder removes the
  `*.jsonl.trim` and `*.jsonl.cut` (§5.6) files a crash left there, and
  deleting a chat's entries or meta removes its copies. Both only try: a copy
  that cannot be removed is logged and stays, with the text in it. Where that
  text has to be gone, check that no such file is left. An older version does
  not know them: after going back to one, stop the worker and remove them by
  hand.
- **Deletes rewrite or remove.** `delete_entries` / `delete_meta` rewrite
  the file from the live snapshot via tmp-file + rename; when the session
  state becomes empty the file is removed. `delete_active_leaf` appends a
  `{"type":"leaf","entry_id":null}` line instead (nothing when there is no
  leaf): deleting a session clears the leaf, then the entries, then the
  meta, so no step copies the transcript it is about to remove.
- **Lazy write-through cache, bounded.** `Mutex<Cache>`: a session's file is
  replayed on first transcript access (read one line at a time, never whole), then kept
  in sync by writes. Past `CACHE_BUDGET_BYTES` (256 MiB of live JSONL: the
  last record of each entry plus the current meta, so a large draft counts;
  superseded revisions and metas do not) the least recently
  used sessions are evicted and replayed again on next touch; the session in
  use always stays. A replay publishes only if the session's eviction count
  did not change while it read, so state evicted with newer writes cannot
  come back. Coherent because of the single-writer + per-session-lock model.
  A restart is just an empty cache — replay rebuilds identical state (pinned
  by `persistence.feature`'s restart scenarios and fs unit tests).
- **Filename encoding.** `[A-Za-z0-9._-]` pass through; every other byte
  becomes `%XX`. Session ids are caller-supplied via `session::ensure`, so
  this both keeps filenames portable and blocks path traversal
  (`../escape/...` cannot leave `data_dir`). `decode_session_id` is the
  strict inverse; undecodable filenames in `data_dir` are skipped with a
  warning.
- **Crash tolerance.** A truncated trailing line (crash mid-append) and any
  malformed line are warn-and-skipped on replay; one corrupt row never takes
  down the session or `list_metas`.
- `get_meta` and `list_metas` return metadata from resident sessions or a
  separate, size-bounded index. A cold lookup scans backwards to the last
  valid metadata record. The index checks the file stamp before reuse, and
  listings enumerate the directory to discover new or removed sessions.
  Cold scans run one at a time. An individual lookup can use an indexed
  result while a listing reads a different file.
  Metadata reads do not load or evict transcript entries.
- **Attachment index.** `attachment_owners` (lookup by attachment id alone,
  for `session::read-attachment` and the `@attachment` mention) answers from
  `attachment id -> sessions`, built by one walk of
  `attachments/<encoded session>/*.json` on first use and kept by
  every write and removal of one. Several
  sessions hold one id after a fork (copies under the same id); the service
  answers from the session the caller named when it is a holder, else the
  first (sorted).
- **Copies on fork.** `copy_attachment` hard-links `<id>.bin` into the new
  session's folder (a `.bin` is never written in place) and writes its own
  `<id>.json`; where the file system has no links it copies the file. Either
  way no bytes pass through memory, and each session's files are removed
  without touching the other's.
- **Uploads in parts** (`store/uploads.rs`). An open upload is two files in its
  session's attachment folder: `<upload_id>.upload`, its state, and
  `<upload_id>.part`, the bytes, whose length is how much is held. The SHA-256
  is made as they arrive; after a restart it is made again from the part. The
  finish renames the part to `<attachment_id>.bin`, then writes the `.json`,
  as `put_attachment` does (no fsync in either), so a listed attachment always
  has its bytes, and one cut between the two steps is completed by the next
  finish. The state stays, marked finished, to answer a finish sent again. A
  worker from before uploads ignores both files. `main.rs` sweeps the uploads
  idle for over 24 hours at boot and every 15 minutes, those whose state does
  not read included (by when their files were written); a file that cannot be
  removed is logged and left for the next sweep. Deleting the session removes
  its own.
- **Names.** `add_attachment` and `create_upload` hold one lock
  (`Uploads::naming`) from reading the names taken, in the sidecars and the
  open uploads, to writing the `.json` or `.upload` that takes the new one.
  `put_attachment` writes the name it is given: a copy's, or an older bridge's.
  `create_upload` looks for the `client_key` and counts the open uploads under
  the same lock. A sidecar that does not read is warned about and passed over.

### 5.3 BridgeStore

Implements the same trait by calling the **main** instance's
`session::store::*` functions over a dedicated SDK connection
(the bridge adapter's `config.url`), one `call` per trait method with
`config.timeout_ms`. Failures (unreachable main, malformed replies)
map to `StoreError` → `session/storage`; the bridged mutation fails cleanly.
The bridged instance never caches — the main's store (and its cache) is the
source of truth. A transcript read asks for summaries
(`list-entry-summaries`) and then only the bodies it returns
(`get-entries`), never the whole session twice; against an older main that
answers `function_not_found` for those two, it falls back to `list-entries`.
Attachments are read, and upload chunks sent, 1 MiB a call, so none has to
outlast `timeout_ms`; a copy is made by the main. A new file is one
`add-attachment` call, named by the main. An older main gets whole
files named from a listing of its own, answers metadata only in that listing,
and refuses an upload when it is started.

### 5.4 The store protocol (`session::store::*`, fs mode only)

Twenty-eight functions registered by `store_protocol::register_store_protocol`:
the raw store trait methods 1:1 (`get_meta`, `put_meta`, `delete_meta`,
`list_metas`, `get_entry`, `put_entry`, `commit_append`, `list_entries`,
`list_entry_summaries`, `get_entries`, `delete_entries`, `get_active_leaf`,
`set_active_leaf`, `delete_active_leaf`, the attachment and upload calls and
`stored_sizes`) plus `publish_events` (§6.3). They bypass all domain logic by design — they are
deployment plumbing for bridges, not an app API. Bridge-mode instances never
serve them (a bridge forwarding to itself would recurse; boot also fails when
the bridge adapter's `config.url` equals the local `--url`). Deployments must
deny them to agents.

### 5.5 A pass over every chat

`SessionStore::open_apart` reads one session without the cache
(`ApartSession`): it replays the file into an index of its own and reads the
bodies from the same open file. A pass over every session through the cache
would evict the ones people use; this one takes no cache lock, and a rewrite
or a trim meanwhile leaves the file it opened as it was. Only a store that
`holds_files` has it. `session::tool-output::report` and the nightly pass use
it, and hold one chat's index and one 4 MiB chunk of results at a time.

### 5.6 The nightly pass that deletes tool output

Off by default. `SessionService::delete_old_tool_output` goes over every chat;
`nightly.rs` starts it.

- **Switching on.** `session::tool-output::report` returns `to_enable`.
  `session::tool-output::enable-nightly-deletion` requires that exact object
  from one of the last 50 reports completed within 24 hours by this service.
  It is a person's: a call of a conversation, a delivery to an observer and a
  call without a connection are refused, by what the engine put on the
  invocation. The payload supplies only the count.
  `session::tool-output::disable-nightly-deletion` takes no arguments. A storage change discards the counts.
- **The record.** `tool-output-deletion.switch` in the data folder is the
  only switch. An atomic replacement records the state, time, calling
  connection, rules version, limits and, while on, the accepted count.
  Missing, unreadable or incompatible records mean off. Bump `RULES` when
  broadening eligibility. A test pins the limits and the reader list.
- **Scheduling.** `SessionBuildContext` holds a single `Nightly` across
  runtime swaps. Its `whole_store` mutex holds the last deletion result
  and excludes concurrent reports and passes, even across a reload.
  The observer lock serializes changes to the switch and schedule with
  final replacements. Startup and storage changes follow the current
  folder. Only a delivery from the worker's own `cron::on-tick` observer
  starts a pass through `session::tool-output::on-night`.
- **When it runs.** At 03:00 UTC. `cron::on-tick` does not make up for a night
  the cron worker was not running. Its timer stands still while the computer
  sleeps, so the tick can come hours late.
- **One chat**, in this order:
  1. `judge_chat` reads it apart from the cache and applies the rules, as the
     report does. A chat with a line that is no JSON stops here: a rewrite would
     drop the line, and a whole record can be glued into it.
  2. The question cards in the transcript have to be closed, by the list read
     when the pass began or by the chat's settlements. This comes before the
     copy, so that a card nobody ever closes does not cost one each night.
  3. `SessionStore::rewrite` writes the file anew to
     `<encoded_session_id>.jsonl.cut` with the results cut, and syncs it. It
     goes the way of a trim (§5.2), so superseded lines go too. Entries and the
     meta keep fields this version does not know. Each changed message
     gets its next revision in the file and the copy's index summary.
     The live cache still holds the old revisions until the rename.
  4. Under the session's lock, `may_still_cut` checks the switch, the
     questions and held calls of the chat and of those above it, by their ids,
     the question cards, and the state they are all in. It has 3 seconds for all
     of that, since a message to the chat waits meanwhile. When it takes longer,
     the pass ends.
  5. `Rewrite::put_in_place` renames the file under the lock of the cache
     (§5.2), which all stores on the folder share, only while the worker has its
     engine, and only if the chat's file is still the one read in step 1, to the
     byte. Every change adds a line or replaces the file, so this proves that
     each entry is still the one judged and that the chat was not used. It also
     covers a bridged instance, whose writes do not take the session's lock.
     The last check before rename reads the switch again.
  6. After a successful rename, still under the session lock, the pass
     publishes one `session::on-message-updated` per cut result if observed.
     The snapshot has the shortened message, its new revision and the chat's
     metadata. Its timestamp is the unchanged `updated_at`, which the console
     uses to sort chats. `details.output_removed.at` records the removal time.
     An edit with an older `expected_revision` now fails without writing.
- **A crash** leaves the old file or the new one, each complete. A `.cut` file
  left behind is never listed; the next start, rewrite or delete of the chat
  removes it.
- **Stopping.** The worker reads the switch before the pass and each chat.
  Disabling and replacing a file take the same lock. Once disabled, the
  pass discards any prepared copy. It also checks how many times the
  switch was turned off since its tick, so a quick re-enable cannot
  revive it. A replacement that already held the lock can finish first.
  Switching folders, moving to a bridge or shutting down retires the store.
  That stops a copy in progress and prevents the rename.
- **Search.** The cached text excludes tool results, so it remains valid.
- **Not installed is not known.** To a caller, a harness or an approval gate
  that is not installed looks like one that restarts. Deleting can wait for a
  night, so in either case the pass does not start, or ends where it is. What it
  cut before stays cut.

## 6. Event pipeline

### 6.1 Event functions

Six private event functions, registered first by
`events::register_event_functions`: `session::on-created`,
`session::on-message-added`, `session::on-message-updated`,
`session::on-status-changed`, `session::on-meta-updated`,
`session::on-deleted`. Each handler returns the event it is called with
(`WithSessionMetadata<E>`: the event's fields plus `session_metadata`), so
its observers receive the event, and its request and response schemas are
the same. `private` means only this worker may call them: a call from
another worker would be a forged event.

The functions take no args. Observers live in the engine, which hands each
call to the observers whose filters match. Consumers filter on `input.session_id`, `input.message.role`
(message events) and `input.session_metadata.<key>`. The payload carries
`session_metadata` (the session's `SessionMeta.metadata`, omitted when it
has none) for the tenancy filter: `session::on-meta-updated` carries the
**post-update** metadata, `session::on-deleted` the **as-of-deletion**
metadata. A `kind:"custom"` entry's `session::on-message-added` event
carries `custom` and no `message`, so a role filter never matches it.

All six carry `trace_hidden` metadata and are called inside an
`iii.tag.hidden` baggage scope: every mutation (every streaming delta) calls
one, so trace UIs hide them by default.

### 6.2 Emitter and sinks

Handlers publish through `EventSink::publish_all(&[EmittableEvent])`, where
`EmittableEvent = { event: SessionEvent, session_metadata }`.

- **fs mode** — the sink is the `Emitter`: for each event, (a) when the
  event's function is observed (`EventDeliverer::is_observed`, one atomic
  load in production), call it with the event plus `session_metadata` via
  `EventDeliverer::call` (production: `iii.call` with `CallAction::Void`,
  log-and-swallow failures); (b) when `session::store::on-events` is
  observed, wrap the event in an `EventEnvelope` and call that function with
  it once (§6.3). Nothing is serialized for an unobserved function.
- **bridge mode** — the sink is `RemotePublisher`: serialize the mutation's
  events into envelopes and make **one** `session::store::publish-events`
  call to the main. Log-and-continue on failure (the mutation already
  succeeded; this is the same best-effort stance as the `Void` calls — see
  §11).

`EventDeliverer` is a trait so tests substitute a recorder for the bus.

### 6.3 Cross-instance propagation

```mermaid
flowchart LR
  subgraph b1 [bridged instance B1]
    h1[handler] --> s1[service] --> rp1[RemotePublisher]
    relay1["relay fn session::bridge::recv::&lt;uuid&gt;"] --> em1[local Emitter] --> obs1[B1 observers]
  end
  subgraph mainI [main instance, fs]
    pubfn[session::store::publish-events] --> emM[main Emitter]
    emM --> obsM[main observers]
    emM --> feed["session::store::on-events"]
  end
  subgraph b2 [bridged instance B2]
    relay2[relay fn] --> em2[local Emitter] --> obs2[B2 observers]
  end
  rp1 -->|envelopes| pubfn
  feed -->|observer| relay1
  feed -->|observer| relay2
```

- Every instance registers the private function `session::store::on-events`
  (payload = envelope), and only an fs-mode instance calls it. Each bridged
  instance, at boot (`attach_bridge_relay`), registers a uniquely named relay
  function on the **main's** engine (`session::bridge::recv::<uuid>` —
  unique so multiple bridges never collide) and observes the main's
  `session::store::on-events` with it (`capture: [output]`; the relay reads
  each event envelope at the `Observed` delivery's `output`). The returned
  `BridgeRelay` keeps the `ObserverHandle`; retiring the runtime disposes it.
- `publish-events` ingests envelopes through the main `Emitter` — so the
  main calls its own event functions **and**, once per event,
  `session::store::on-events`, which the engine delivers to every attached
  bridge, the originator included.
- The relay handler emits each envelope through the bridged instance's
  **local** `Emitter` only (it never calls `session::store::on-events`) — it
  never re-publishes, so there are no echo loops.
- **Single-path rule:** a bridged instance never emits locally at mutation
  time. Its own observers receive events via the main → relay like every
  other instance. One canonical path, no dedup logic, identical payloads
  everywhere; cost is one extra fire-and-forget hop for the originator.
- The envelope carries `session_metadata`, so each instance's engine applies
  its observers' tenancy filters with full fidelity.

### 6.4 Restart behaviour

Observers live in the engine, not in session-manager. When the worker
restarts, the engine keeps its functions' observers (`pending` while the
functions are gone) and activates them again when the functions register;
nothing in session-manager needs rebuilding. A bridged instance's relay
function and observer are owned by its connection to the main engine: the
SDK re-registers the function and replays the observer, with the same id,
after a reconnect, so a bridge re-attaches after a main-engine restart.
Events emitted while a bridge is detached are not replayed to it.

## 7. Configuration and boot

Runtime config lives in the **`configuration` worker** under id
`session-manager`; [`configuration.rs`](../src/configuration.rs) owns the
integration. On first boot (no stored value) the built-in
[`WorkerConfig::default()`](../src/config.rs) is registered as
`initial_value`; an optional `--config <path>` may seed from YAML instead.

```yaml
adapter:
  name: fs | bridge
  config:                  # shape depends on the adapter name
    data_dir: data/session-manager          # relative to III_COMPOSE_DIR
    # url: ws://main:49134                  # bridge (required)
    # timeout_ms: 5000                      # bridge (default 5000)
default_list_limit: 50
max_list_limit: 500
```

Boot rules (see `main.rs` header for the full sequence):

- **Connect first, then config.** After the engine connection, `register_config`
  registers `WorkerConfig::json_schema()` (+ the seed as `initial_value` when
  one is supplied or nothing is stored yet) and `fetch_config` reads the
  authoritative, env-expanded value. `configuration` is a **required boot
  dependency** — a failed register/fetch aborts startup.
- A missing/unparseable `--config` seed ⇒ warn + rely on the stored entry (or
  the built-in default registered on first boot); the seed never overwrites an
  already-stored value.
- **Invalid bridge `config` ⇒ fatal.** A bridge without a `url` fails at parse
  time, so a misconfigured bridge never silently falls back to writing a local
  fs store.
- Registration order: the six event functions + the internal
  `session::store::on-events` feed (both registered unconditionally, even in
  bridge mode, so a later bridge→fs reload has them ready) → `build_runtime`
  for the boot adapter → the `session::store::*` protocol (mode-gated) → the
  40 functions → `session::tool-output::on-night` →
  `session::on-config-change` and its observer of `configuration::on-updated`
  → `session::config-status`. Last, the worker follows the switch in the
  current data folder.
  Handlers read the live runtime from `AppState` per call, so registration
  happens once and never needs to repeat across a reload.
- **Adapter hot-reload (full).** Every field reloads live. On
  `configuration:updated`, `session::on-config-change` re-fetches the
  authoritative value under the serialized `reload_lock`:
  - **Adapter unchanged** (only the list limits differ): swap the shared
    `ConfigCell` so `list` / `messages` pick up the new limits per call. No
    store/sink rebuild.
  - **Adapter changed** (fs↔bridge, a new `data_dir`, a bridge url/timeout):
    `build_runtime` constructs a fresh `SessionRuntime`; a failed build keeps the
    previous runtime (last-good) and records `Rejected` for `session::config-status`.
    On success the runtime is swapped under the write lock, then `resync_observers`
    replays the new store's state through the event functions (and
    `session::on-deleted` for sessions gone across the swap) so observers stay
    real-time. The replay asks the new emitter which events it wants first and
    builds only those; the pre-swap sessions are listed only while
    `session::on-deleted` is wanted. The previous bridge relay's observer is
    disposed and its connection shut down afterward.

  The handler ignores the delivered event and re-reads via `configuration::get`,
  so a direct call cannot inject config — it is denied to agents in
  `iii-permissions.yaml`.
- Shutdown awaits `shutdown_async` on the local connection and, when a bridge
  runtime is live, disposes the relay's observer and shuts the remote one
  down as well.

## 8. Error model

`SessionError` variants render as `code: message`; the code is the stable
contract (see [integration.md §6](integration.md)). Mapping happens once, in
`From<SessionError> for Error` (always `Error::Handler`). Codes:
`session/not_found`, `session/entry_not_found`, `session/parent_not_found`,
`session/invalid_entry_kind`, `session/details_not_supported`,
`session/empty_batch`, `session/invalid_cursor`, `session/invalid_request`,
`session/storage`. Adding a variant means: add the code, a `Display` test in
`error.rs`, and an `errors.feature` scenario.

## 9. Determinism hooks recap

Everything a test needs to pin exact behaviour is injectable: `IdGen`,
`Clock`, `SessionStore`, `EventDeliverer`, `EventSink`. The production binary
is one specific composition of those; the BDD world is another.

## 10. Testing architecture

- **`tests/bdd.rs`** (cucumber, `harness = false`, scenarios serialized).
  Tags: `@pure` needs nothing; `@engine` soft-skips without a reachable
  engine (connect-or-skip `OnceCell` in `tests/common/engine.rs`,
  only on the engine `III_ENGINE_WS_URL` names, set explicitly: there is
  no default URL), and
  also on an engine that already runs session-manager (a worker named
  `session-manager` or any `session::*` function registered) or whose
  workers or functions cannot be listed (or list unreadable rows): the
  in-process surface would collide with it and the scenarios would write
  into its real store. The check runs again after registration (before the
  readiness probe) and before every @engine scenario: every `session::*`
  function must be the harness's own, since an engine restart makes the SDK
  replay the harness's registrations, a race a real session-manager can
  win; a failed check skips the rest of the run. Remaining window: a
  takeover in the middle of a scenario still reaches the rest of that one
  scenario. The harness connects as `session-manager-bdd:<pid>` with an
  explicit identity (`III_WORKER_NAME` / `III_NAMESPACE` ignored). Pure
  check: `tests/common/engine_guard.rs`, unit-tested by
  `tests/engine_guard.rs`. Run the scenarios against a dedicated engine
  with no session-manager.
- **@pure stack** (`tests/common/world.rs`): per-scenario production stack —
  real handlers/service/emitter — over a real `FsStore` in a tempdir, with
  `SeqIds` + `FakeClock` and a recording deliverer that stands in for iii:
  scenarios add observers with filters, and it applies them with iii's
  filter language (`iii_sdk::Filter`) to every call the emitter makes.
  Feature files assert exact ids (`e_001`), timestamps, on-disk files,
  calls, and deliveries.
  `reopen_fs()` swaps in a fresh store over the same dir = restart
  simulation.
- **@engine stack** (`tests/common/workers.rs`): registers the production
  fs-mode surface in-process against a live engine once per test binary
  (`Shared { data_dir }` exposes the JSONL dir for readback steps).
  `tests/common/bridge.rs` builds bridged-instance stacks (BridgeStore +
  RemotePublisher + relay + local emitter-with-recorder) against the same
  engine — that is how `engine_bridge.feature` proves the propagation matrix
  (B1 mutation → B1/B2/main observers exactly once, filters at each edge)
  on a single engine. `tests/common/reload.rs` builds a second fs-mode
  runtime on the same engine and changes its adapter through
  `apply_runtime`: that is how `engine_adapter_reload.feature` proves a
  hot-reload calls `session::on-deleted` for a session the new store lacks.
  Engine observers and relays are disposed after each scenario.
- Unit tests live next to what they pin: fs replay/encoding/truncation in
  `store/fs.rs`, envelope roundtrip + observation gating in `events.rs`, cursor codecs
  in `service.rs`, config resolution in `config.rs`, unreachable-main mapping
  in `store/bridge.rs`, the post-reload resync and what it reads per observed
  event function in `resync.rs` and `configuration.rs`.
- Conventions: every scenario asserts the full observable contract (response
  + events fired *and not fired* + state readback) and carries a
  `# Prevents:` comment naming the regression it catches. Gherkin gotcha: a
  feature description line must never *start* with the word "Scenario" — the
  parser reads it as a keyword.

Verification commands (CI parity):

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features          # @engine skips without III_ENGINE_WS_URL
III_ENGINE_WS_URL=ws://127.0.0.1:<port> cargo test --test bdd -- --tags @engine
                                   # a bare engine, no session-manager
./target/debug/session-manager --manifest | jq .
```

## 11. Sharp edges and known limitations

- **Superseded lines stay until the next look of the timer** (§5.2), 30 seconds
  after the last one ended, and until they outweigh the live ones. The harness
  stores a streamed reply whole every 150 ms, so the file grows in between. For
  a reply that grew to 200 KB in 5 minutes it reached 37 MB in a chat that held
  nothing else, and 225 MB in one with 100 MB of live text; for a reply of 1 MB,
  190 MB and 303 MB. The first look after a start reads every file of 16 MiB or
  more once.
- **The nightly pass asks the local harness and approval gate only.** A chat of
  a bridged instance can wait for a person on another engine. Its status and
  the question cards in its transcript still keep it.
- **An unreadable question stops the nightly pass for good**: the harness counts
  it each night. The log and the report's `last_deletion` say so.
- **An unreadable held call does not**: the approval gate leaves it out of its
  list and does not say so. The chat's status `working` usually still keeps it.
- **A fork with a copy of a question card is not cut until the copy is answered or dismissed in it.** The harness knows the
  card only as the source's, and the pass does not ask about the source.
- **A line that is no JSON keeps a chat from the nightly pass, but not from a
  trim** (§5.2), which drops it.
- **`session::list` is O(all sessions)** — full meta scan + in-memory sort
  per call. Fine for thousands of sessions; an index is a backend concern if
  it ever isn't.
- **Best-effort event window in bridge mode:** if the mutation succeeds but
  `publish-events` fails (main died in between), those events are lost
  (logged). Same class of guarantee as the `Void` calls; consumers already
  tolerate lost and unordered events, so the recovery is a read-back.
- **Events emitted while a bridge is detached** (main engine restarting)
  never reach it (§6.4).
- **Lookup by attachment id is O(sessions) on a bridged instance:** the
  trait's default `attachment_owners` walks the main's sessions through the
  store protocol per call (the main itself answers from its index). Fine for
  the reads it serves (an agent's read, a mention hover); a
  `session::store::*` lookup is the fix if it ever isn't.
- **Lock-map growth:** one entry per session touched per process lifetime,
  by design (never freed).
- **`session::store::*` is a god-mode surface** — raw writes bypass all
  invariants in §3. It exists for bridges only; keep it denied to agents and
  out of app code paths.

## 12. How to extend

- **New function:** new `src/functions/<verb>.rs` with typed request/response
  (+ doc comments), a service method returning
  `(response, Vec<EmittableEvent>)`, a `handle` wrapper, one `register(...)`
  line in `register_all`, a dispatch arm in `tests/common/world.rs`, and a
  feature file. If it mutates, take the session lock and decide which event
  it fires (every mutation has an event — `set_active_leaf` is the one
  spec'd exception).
- **New storage adapter:** implement `SessionStore` (store/fetch only — no
  ordering/counting logic), add a `StorageAdapter` variant + its typed config
  struct (`deny_unknown_fields`) + a `main.rs` wiring arm. Decide whether it is
  *authoritative* (serves the store protocol + events feed, like fs) or
  *deferring* (like bridge). Reuse `persistence.feature`'s restart scenarios as
  the acceptance bar.
- **New event function:** add the `ON_*_FN` const + `EventKind` variant +
  payload struct, register it in `register_event_functions`, add its
  `event_spec` to `surface::catalog` (and its golden), extend
  `EventEnvelope::to_emittable`, and cover its filters in
  `event_filtering.feature`. Remember envelopes must round-trip it
  (`envelope_roundtrip_preserves_event_and_metadata` test).
