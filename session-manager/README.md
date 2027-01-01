# session-manager

Durable, reactive store for conversations. A session is an append-only
log of typed message entries (user, assistant, function_result, custom
— with optional fork branches) plus a small metadata record (title,
description, coarse status, app-defined metadata). Any worker or client
appends and reads over the bus; every mutation calls one of seven event
functions that consumers observe, so a chat UI, bot, or dashboard renders
live with no polling and no separate publish call. It runs no agent logic —
it is the conversation database the [harness](https://github.com/iii-hq/workers/tree/main/harness) family drives, and
it is independently useful as a real-time chat store for any app.

## Install

```bash
iii call compose::add worker=session-manager
```

`iii call compose::add` resolves the worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose project.

## Quickstart

Create a session, append a message, read the transcript back:

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let created = iii
        .call(CallRequest::new(
            "session::create",
            json!({ "title": "Weather question", "metadata": { "owner": "u_1" } }),
        ))
        .await?;
    let session_id = created["session_id"].as_str().unwrap().to_string();

    iii.call(CallRequest::new(
        "session::append",
        json!({
            "session_id": session_id,
            "message": {
                "role": "user",
                "content": [{ "type": "text", "text": "What's the weather?" }],
                "timestamp": 1717800000000_i64
            }
        }),
    ))
    .await?;

    let transcript = iii
        .call(CallRequest::new(
            "session::messages",
            json!({ "session_id": session_id }),
        ))
        .await?;

    println!("{transcript:#?}");
    Ok(())
}
```

To render live instead of polling, register a handler function and observe
an event function with it:

```rust
use iii_sdk::{Capture, Error, RegisterFunction, Source};
use serde_json::{json, Value};

iii.register_function(
    "my-ui::on-message-updated",
    RegisterFunction::new_async(|event: Value| async move {
        // full updated message + monotonic revision; keep the highest
        println!("{} rev {}", event["entry_id"], event["revision"]);
        Ok::<_, Error>(json!({ "ok": true }))
    }),
);

// one session's assistant messages, as they stream
iii.observe(
    Source::function("session::on-message-updated")
        .filters(json!({
            "input.session_id": { "$eq": session_id },
            "input.message.role": { "$in": ["assistant"] },
        }))
        .capture([Capture::Output]),
    "my-ui::on-message-updated",
);
```

Streaming an assistant reply uses the same primitives: append an
(initially empty) assistant message, then call `session::update-message`
as tokens arrive — each update calls `session::on-message-updated` with an
incremented `revision`.

The full function surface (49 `session::*` functions: lifecycle,
messages, branching/fork, attachments, archive) is documented in the spec and on each
function's registered schema — see `iii call engine::workers::info name=session-manager`.

Two functions write a session's title, description and metadata.
`session::set-meta` replaces the whole metadata map with the one it is given,
all but two keys that others write while a client holds its copy of the map:
`archived_at` (below) and `context_kept`, what is kept in the conversation's
Context, stay as stored, present or absent, and `session::patch-meta` is how
`context_kept` changes.
`session::patch-meta { session_id, title?, description?, set?, unset?, touch?, expected_title? }`
merges on the server, under the session's write lock: each key in `set`
replaces that top-level key whole, each key in `unset` is removed, and every
key the patch does not name stays as stored, so two writers that each change
their own keys never lose one another's. A key named in both `set` and
`unset` is refused (`session/invalid_request`), an unknown session is
`session/not_found`, and a patch that changes nothing writes nothing. It
calls `session::on-meta-updated` once, with the merged metadata, and answers
`{ meta }`. Like `set-meta`, a write bumps `updated_at`, which orders
`session::list`; `touch: false` keeps it, for writes that are not activity
(the harness moving a conversation into a project) and must not re-order
lists; the write and its event happen all the same. With `expected_title` the
patch is written only while the session still has that title; otherwise nothing
is written and `meta` is the session as it is, so a title made from an earlier
one never undoes a rename. Write metadata with
`patch-meta` unless you mean to replace it all.

`session::list` accepts `roots: true` to keep only sessions whose metadata
has no `spawned_by` key (missing or empty metadata qualifies). Omit `roots`
or set it to false to include sub-agents. This combines with `status`,
`kinds`, `harnesses` and `metadata` filters before ordering and pagination,
so `limit` counts matching root sessions. `side_chats: false` also leaves
out side chats (metadata `side_chat_of`), which a chat shows inside their
conversation rather than as rows.

A conversation is archived when its root session has `metadata.archived_at`
(epoch ms). `session::archive { session_id }` sets it and
`session::unarchive { session_id }` removes it (`at`, epoch ms and at most
now, records an earlier date for an import or a demo seed), both under the session's
write lock without bumping `updated_at` (so an unarchived conversation
returns to its old place), both answering `{ meta, changed }` and calling
`session::on-meta-updated` only when something changed; archiving again
keeps the first date. The event's `timestamp` is read under that lock, so
a later commit never carries an earlier time; two in the same millisecond
carry the same one, and a client that gets an archive and an unarchive of
one session with equal times cannot order them (it re-reads the session).
They take only a root: a session whose metadata has
`spawned_by`, `parent_session_id` or `side_chat_of` is
`session/invalid_request`, an unknown one `session/not_found`. Sub-agents
and side chats are never marked: a session counts as archived when it or an
ancestor (followed through `parent_session_id`, else `side_chat_of`, each a
non-empty string; a cycle or a missing parent ends the walk) has the key.
Only these two functions write it: `session::patch-meta` (`set` or `unset`),
`session::create`, `session::ensure` (when it creates) and
`session::set-harness` (`unset`) refuse `archived_at` with
`session/invalid_request`; `session::set-meta` keeps the stored value
whatever map it is given, and `session::fork` drops it.

A conversation is pinned while its root session has `metadata.pinned: { at,
position }`; the lowest `position` is on top, so every client shows the pins in
the same order. `session::pin { session_id, above?, below? }` sets it and
`session::unpin { session_id }` removes it, both as the archive does: under the
session's write lock, without bumping `updated_at`, and with
`session::on-meta-updated` only when something changed. A new pin goes on top;
`above` or `below` puts it right beside another pinned conversation, also one
that is pinned already. When the one named is not pinned, the conversation is
pinned all the same, as if none had been named, and the answer says which one it
was (`neighbour_missing`): two devices may sort the pins at once. Only a root can be pinned, archiving leaves the pin, and
`session::fork` drops it. The two functions are the only writers of the key, as
with `archived_at`. `session::list { pinned: true }` keeps only pinned
sessions, however old they are.

A conversation is settled while its root session has `metadata.settled: { at,
by? }` (`at` in epoch ms): it is done, and still there. `session::settle {
session_id, by? }` sets the mark, with who did it as the caller says (`person`,
`agent`: the conversation's own, `other_agent`, `rule`), and `session::reopen { session_id }` takes it off, both as the archive
does: a root only, under the session's write lock, without bumping
`updated_at`. It touches no transcript and no file. What goes on outranks the
mark, so nobody has to check anything first:

- While the conversation, a sub-agent or a side chat has the status `working`
  it counts as open. An agent can settle its own conversation in the middle of
  its turn; it is settled once the turn is through.
- The mark goes by itself when somebody writes in it (a user message without an
  `origin`, also into a turn that runs), when a turn begins (the status goes to
  `working`) and when one fails (`error`).
- Settling ends a snooze, and a snooze opens it: done and later are two things.
  An archived conversation can't be settled, one that comes back from the
  archive is open, and `session::fork` drops the key.

Settling knows no conditions. Whoever has one ("once these pull requests are
merged") calls the function when it holds. `session::on-settled-changed` follows
what `session::list` counts, not the mark: `settled: true` comes once nothing in
the conversation works, and `false` when something in it begins again.

A conversation is asleep while its root session has `metadata.snoozed: { at,
until?, woke_at? }` (epoch ms) and `until` lies ahead; without `until` it sleeps
until somebody wakes it. `session::snooze { session_id, until? }` sets it
(again: the new time counts) and `session::unsnooze { session_id, since? }`
removes it, both as the archive does: a root only, under the session's write
lock, without bumping `updated_at`. An archived conversation can't be snoozed; a
snoozed one can be archived and sleeps on when it comes back. `session::list`
compares the time with now, so nothing has to run for a conversation to be
awake. When the time has come and somebody observes `session::on-meta-updated`,
that is called once more, with `snoozed.woke_at` (when it was told) set and
`until` kept; a time that passed while the worker was down is told of when it is
back. `since` (epoch ms) is for a caller that wakes a conversation because of
something that happened: a snooze that began later stays. No status ends a
snooze by itself; the harness wakes a conversation that needs the person.
Sub-agents and side chats sleep with their root, and `session::fork` drops the
key.

A chat group is a label the person puts on root conversations, whatever their
project. Every member carries it whole, `metadata.chat_group: { id, name,
icon?, color?, position, revision }`, so there is nothing else to load, and a
group ends with its last member. `session::groups::save` makes or changes one
for all members in one call (`revision` guards against a change made
meanwhile, `session/conflict`; a name another group has is refused),
`session::groups::assign { session_ids, group_id? }` moves conversations in or
out, and `session::groups::delete` takes the group off all of them and answers
with what `save` needs to bring it back (leave out the old `revision`, and send
at most 500 ids in one call). A call that fails halfway has announced each
conversation it changed; `delete` called again answers only with the rest, so an
undo takes the ids from before the first call. `session::groups::list` names each
group with its members. A conversation is in one group at most, and
`session::fork` keeps it in its source's; a sub-agent or a side chat is in none,
and one that becomes a side chat leaves its group. Only these functions write the two
keys, as with `archived_at`.

What of a conversation the person has seen is `metadata.read_at` (epoch ms) on
its root session. It is unread when its last turn came to its end after that:
`status` `done`, `status_reason` not `stopped`, `status_since` later than
`read_at`. `session::mark-read { session_id, at? }` moves the date forward,
never back; a client sends the `status_since` it had on screen as `at`, so a
turn that ended meanwhile stays unread. `session::mark-unread { session_id }`
puts it right before the last result, and is refused
(`session/invalid_request`) without one. Both take only a root, don't bump
`updated_at`, and call `session::on-meta-updated` only when something changed.
The first turn that comes to its end writes the key, so a conversation without
it counts as read. Only these write it, as with `archived_at`, and
`session::fork` drops it.

`session::list` also takes `settled`, `snoozed` and `unread`, each `"exclude" |
"only" | "any"` (default `any`), `grouped: true` (only sessions in a group),
`order: "settled_desc"` (the last settled first) and `order: "snoozed_asc"` (the
first to wake first, then those without a time). `unread: "only"` answers what a
person hasn't read yet by the rule above.

`session::list` and `session::search` take `archived: "exclude" | "only" |
"any"` (default `any`, so the harness's tree walk and cascade delete still
see every child). The mention menus always leave archived conversations out:
`session::mention::search` never offers a session that counts as archived,
and `session::attachments::mention::search` offers nothing for one. `session::list` also takes `order: "archived_desc"` (the
own `archived_at`, newest first, then `updated_at`, then id; the unarchived
last) and `"size_desc"` (the tree size, largest first, then id),
`include_size` (each row gets `size`; only the page's trees are read unless
`size_desc` or `include_totals` needs them all) and `include_totals`
(`totals: { count, bytes? }` over the whole filtered set; `bytes`, the union
of the trees, only with `include_size`); `limit: 0` with `include_totals`
answers the count alone. A cursor carries the keys of its order as they were
(for `size_desc`, the size read when its page was made): in `size_desc` and
`archived_desc`, pages can skip or repeat a session whose size or archive
date changed between calls, so dedupe by id.

`session::sizes { session_ids }` (at most 500) answers `{ sizes: { [id]:
{ bytes, transcript_bytes, attachment_bytes, sessions } } }` for each known
id: the session's tree (itself, its sub-agents and side chats, found by
walking down from the id, so the cost follows that tree), each log as
stored (superseded records included) plus every attachment file (what an
open upload holds included), which is what `harness::delete-session-tree`
frees; files a fork shares with its source on disk count in full for each. Sizes come from a `stat`, never
a log replay; a bridged instance asks its main
(`session::store::stored-sizes`).

A session records the harness that runs it: the agent loop, its tools and
its sign-in. `session::create` and `session::ensure` take `harness` (a worker
name: lowercase letters, digits and `-`, starting with a letter, at most 64
characters; anything else is `session/invalid_request`) and store it only
when they create the session; afterwards only `session::set-harness` changes
it (harness::switch calls it between turns), `fork` copies the current value,
and `session::on-created` carries it. `iii` is the harness worker's own loop.
A session created without one (every session written before the field, and
those an older caller creates) runs in the harness its `metadata.agent`
names (`claude-code`, `pi` and `devin` write it), else in `iii`.
`session::list { harnesses: [...] }` matches on that same reading, so
`harnesses: ["iii"]` finds the old chats too; `[]` matches nothing.

`session::set-harness { session_id, harness, unset? }` moves a session to
another harness. It is internal (harness::switch calls it) and denied to
agents. It validates `harness` as `session::create` does
(`session/invalid_request`; an unknown session is `session/not_found`),
removes the `unset` metadata keys as `patch-meta` does (a switch removes
`model`, `thinking_level` and `speed`), bumps `updated_at`, calls
`session::on-meta-updated` (which carries `harness` on every meta write) and
answers `{ meta }`. A call that changes nothing writes nothing.

The same write records the harness it replaces in `earlier_harnesses`, so a
chat list can show a handoff without reading the transcript: `[{ harness,
message_count }]`, each harness once, in the order they last ran the session
(oldest first), at most 8 (the oldest is dropped). `message_count` is the
session's when it left that harness, which is how the next move knows
whether the current one ran: with no message added since, it is not
recorded, so neither picking another harness for an empty chat nor passing
through one is a handoff. A session without a recorded harness records what
it read as (`metadata.agent`, then `iii`). A session that came back to a
harness has the current one in the list too; leave it out when you show the
earlier ones. `session::list`, `session::get`, `session::on-created` and
`session::on-meta-updated` carry the field, and archiving keeps it. It is
absent when nothing was recorded, which includes every move made before the
field existed.

`fork` keeps the harnesses that ran within the messages it copies, as far as
these counts tell. They can name a harness that never ran in the fork, or miss
one that did, in two cases: a harness ran more than once, because only its last
run is stored, or the session has branches, because the counts cover all of
them and a fork copies one path.

`session::set-status { session_id, status: "error", reason?, failure? }` says
why a turn failed twice: `reason` in words, and `failure` as `{ code,
resets_at_ms? }` for a client that acts on it. The session keeps them as
`status_reason` and `status_failure`, so a chat list tells a used-up plan
(`llm.usage_limit`, with the time its limit resets when the provider says
it) from any other failure without reading the transcript. The harness
writes the code `harness::status` answers. `failure` is kept on `error` only:
the next status clears it. A write that only adds or changes the `failure` of
the same status and reason is announced and keeps `updated_at`, so an old
failed session stays where it is in a list. One without a code of 1 to 128 characters is left
out, a reset that is no whole number is dropped from it, and the status is
written all the same: `failure_problem` in the answer, and a warning in the
log, say what was dropped and what it has to be.

`status_since` (epoch ms, on `session::get`, `session::list` and
`session::on-status-changed`) says since when a session has its status. A new
reason, a failure's code, a rename or a message leaves it where it is. It is
absent until the status first changes, on a fork, and on older records.

`session::messages` items carry the entry `origin` (hook annotations —
e.g. which memory bank fed a generate), so consumers can render
provenance without a second lookup.

They also carry `sender` when the writer knew that no person at this chat
sent the message: `{ "kind": "session", "session_id", "title" }` for a message
another chat's agent sent. `title` is that chat's title at the time, for a chat
that is gone; show the live one. Ignore a `kind` you do not know. A message
without a `sender` is not proof that a person wrote it. `session::append` takes
it, `session::on-message-added`, `messages-tail` and `messages-range` carry it,
and a fork copies it; `content: "usage"` leaves it out. It is a field of its own
because an `origin` marks a message as nobody's own words.

`session::messages { start_at }` opens the first page somewhere on the
path other than its root: `{ "latest_custom_type": "compaction" }` (the
latest entry of that custom type), `{ "first_custom_type": "…" }`, or
`{ "entry_id": "…" }`. The start is found over the entry index, with no
entry body read, and the page then reads only what it returns, so the
harness builds a turn's context from its latest compaction record instead
of paging the whole history. A type with no entry on the path starts at the
root, and so does an `entry_id` off the path (no error: the first entry
is not the one asked for). The first
page answers `start_offset` (path entries before the start); later pages
follow `next_cursor` as usual. An older session-manager ignores the field
and sends no `start_offset`, which is how a caller knows it read from the
root.

`session::search` finds chats by what was said in them: every query word
must land in the session's title or the text of its user/assistant messages
(function calls, their results and thinking are not indexed, but for the pull
request a `github::pr::create` made, see below), as a whole word, a word's
start, or a typo away (one edit from four letters, two from eight, first letter fixed). Hits rank title matches first, then a message
holding the words as a phrase, then a message holding them all, then looser
matches, newest first within each; each carries the title's matched ranges
and, for a message match, a snippet of the best message with its matched
words marked (UTF-16 ranges). `kinds` defaults to `["user"]`; `roots: true`
leaves sub-agents out. A word of digits only never matches with a typo. A
query is at most 256 characters and 16 words; longer is
`session/invalid_request`. The per-session text is cached and
rebuilt when the session's `updated_at` or `message_count` moves or this
instance writes to its transcript.

A query that is only a pull request, as `#12`, `owner/repo#12` or its GitHub
link, finds first the chats that created it with `github::pr::create`, then
the ones whose messages link it. Such a hit has `matched_in: "pull_request"`,
the `pull_request` it matched (`{ repo, number, url, source }`, `source` being
`created` or `mentioned`) and, when a message links it, a snippet of the
newest one that does. A fork or a side chat did not create what its source did:
it mentions it. Chats that write the pull request another way follow as
ordinary hits: `owner/repo#12`, the address without `https://` or a link in the
title, and for the query `#12` also `#12`, `PR 12` and `pull request 12` of any
repository. So does a chat whose pull request the person dismissed from the
context pane, when its text names it. A bare `12` is a word like any other.
With `origin`, only the words of the messages in scope count.

A chat is also found by the branch its folder was on at its last turn, in any
case, by the whole name or from the start of any word in it (`feat/login`,
`login-fix`): a query of one word (`main`, `fix`) finds chats by branch only
below every title and message hit; one of several words joined as in `login-fix`
puts the whole name first, and a start or part of a name below the messages that
hold the query as it stands. Such a hit has `matched_in: "branch"` and the
`branch`. The harness keeps the branch in the session's metadata as
`git: { folder, branch, … }`; it counts only while `folder` is the session's
`fs_scope.root`, is read at each search, and is left out under an `origin`
filter. A query that reads as a pull request is never looked for as a branch.

Each hit also says where it sits, so a client can nest sub-agents and side
chats under their conversation: `parent_session_id` (`metadata.parent_session_id`,
else `metadata.side_chat_of`; `null` when it has neither), `root_session_id`
(the metadata `root_session_id`, else the topmost session reached by walking
those parents up to eight levels, a deleted parent or a cycle ending the walk
where it is, else the hit itself), and `relation`: `subagent` when the
metadata has `spawned_by` (the mark `roots: true` reads), else `side_chat`
when it has `side_chat_of`, else absent. A message match adds `match_count`,
how many of the session's messages hold every query word as a whole word or
a word's start (typo matches are not counted), and the snippet's
`created_at` (ms).

`origin` (for example `{"memory_bank": "notes"}`) narrows the search to
the messages a stamp covers, before ranking and `limit`: an assistant
message whose entry `origin` holds every given key with an equal value,
and each person's message (a user message with no `origin`) it answers,
found by walking its `parent_id` chain back through every non-assistant
entry to the previous assistant message. The first answer in entry order
claims a message, an unanswered message is in no scope, and a user message
carrying its own `origin` (a harness notice) never is. Titles are not
searched under a filter, so every hit has a snippet, and the snippet's
`origin` holds the filter's keys with the stamp's values: the caller's
proof the filter was applied (an older worker ignores the field and
returns none). `{}` or no `origin` searches as before.

Sessions can be mentioned in a chat as `@session(id="<session_id>")`
(see [`crates/mention-contract`](../crates/mention-contract/README.md)).
Two internal functions provide it: `session::mention::search` ranks
sessions by title words or id (top-level chats before sub-agents, e2e
sessions and the asking session left out) and `session::mention::get`
returns the pill, preview card and agent summary — never the parked
draft — and declares the provider, whose details call is `session::get`.

A file attached to a chat is mentioned as `@attachment(id="a_…")`, its
stored attachment id. `session::attachments::mention::search` lists only the
asking chat's attachments (`context.session_id`), newest first, then by name;
`session::attachments::mention::get` resolves an id alone to the pill (name,
size), the card (type, size, added) and the summary, and names
`session::read-attachment` as the details call. That function is how an agent
reads any attachment by id (`session_id` optional): a text file, or an office
document as the markdown `document::to-markdown` makes of it, comes back in
character windows (`offset`, `max_chars`, `next_offset`); a PDF, an image or
any other file comes back with `how_to_read`, the exact `fp::pipe` calls that
convert it (`pdf::to-markdown`) or save a copy in a temporary folder outside
the agent's working folder, checked against the functions the engine has (a
missing worker is named instead). A document without text says so, and one that
does not convert comes back with the converter's reason, or the call that
installs the `document` worker; both with the save call. Agents may call it
without approval; the two mention functions are denied to them.

### Large files and file names

`session::put-attachment` takes a file in one message, up to
`max_attachment_bytes`. A larger one, up to `max_upload_bytes` (209715200
bytes, 200 MiB, by default), goes in parts:

1. `session::upload-start { session_id, name, mime, size, client_key? }`
   answers `{ upload_id, name, chunk_bytes, received, expires_at }`. Always
   send a `client_key`, a new UUID for each file picked: a start sent again
   with it answers the same upload, instead of a second one beside a first
   that nobody knows of.
2. `session::upload-chunk { session_id, upload_id, offset, data }` sends at
   most `chunk_bytes` (8 MiB) as base64 from the `received` last answered. A
   chunk sent again is answered again; one that starts anywhere else is
   `session/upload_offset_mismatch`, and the message says how much is held.
3. `session::upload-finish { session_id, upload_id, sha256? }` answers what
   `session::put-attachment` does, and may be sent again.

`session::upload-status` says where to go on after a dropped connection, and
`session::upload-abort` gives an upload up. The parts wait on disk, not in
memory, so an upload goes on after the worker restarts; one that no byte
reaches for 24 hours is removed. A client that lost everything but its
`client_key` starts again with it, goes on from `received`, and finishes: the
file ends up in the session once, even when the first finish had worked.

No two files of a session have the same name, open uploads included: a second
`report.pdf` is stored as `report-2.pdf` (`backup-2.tar.gz`, `notes-2`), and
the answer carries the final name. Names that differ only in case or in how an
accent is composed are the same. Sessions from before this keep the names they
have.

`session::get-attachment` answers a whole file up to 47 MiB, what the engine
carries in one message (a browser or a phone takes less: 12 MiB). A piece of a
file of any size comes with `offset` and `length` (at most 8 MiB).

## Event functions

The worker hosts one function per kind of mutation. Each is private (only
this worker calls it), and its handler returns the event it is called with,
so an observer receives the event. The worker calls a function only while
something observes it. None takes args (an observer that passes args gets
`INVALID_ARGS` from the engine); observers select events with filters on the
event's fields. iii delivers each call to every observer whose filters match.

Every event carries `session_metadata`: the session's `SessionMeta.metadata`
(the tenancy hook, e.g. `{ "owner": "u_1" }`) as of the mutation, omitted
when the session has none. `session::on-meta-updated` carries the metadata
after the update, `session::on-deleted` the metadata the session had before
deletion.

| Function | Args | Called when | Event (what observers receive) |
|---|---|---|---|
| `session::on-created` | none; filter on `input.session_id`, `input.session_metadata.<key>` | A session is created (create / ensure / fork) | `{ session_id, title, description, status, forked_from?, harness?, earlier_harnesses?, created_at, session_metadata? }` |
| `session::on-message-added` | none; filter on `input.session_id`, `input.message.role`, `input.session_metadata.<key>` | An entry is appended | `{ session_id, entry_id, parent_id, message?, custom?, origin?, sender?, timestamp, session_metadata? }` |
| `session::on-message-updated` | none; filter as `session::on-message-added` | A message's content changes (streaming deltas) | `{ session_id, entry_id, message, revision, origin?, timestamp, session_metadata? }` |
| `session::on-status-changed` | none; filter on `input.session_id`, `input.session_metadata.<key>` | Status moves between idle/working/done/error, or its reason or failure changes | `{ session_id, status, previous_status, status_reason?, status_failure?, status_since?, timestamp, session_metadata? }` |
| `session::on-meta-updated` | none; filter as `session::on-status-changed` | Title/description/metadata or harness change | `{ session_id, title, description, metadata?, harness?, earlier_harnesses?, timestamp, session_metadata? }` |
| `session::on-settled-changed` | none; filter on `input.session_id`, `input.settled`, `input.session_metadata.<key>` | A conversation counts as settled (marked, and nothing in it works), or as open again | `{ session_id, settled, by?, timestamp, session_metadata? }` |
| `session::on-deleted` | none; filter as `session::on-status-changed` | A session and its entries are removed | `{ session_id, timestamp, session_metadata? }` |
| `session::store::on-events` | none | Internal, fs-mode instances only: once per event, for bridged instances (see Storage adapters) | `{ function_id, payload, session_metadata? }`: `function_id` names the event function, `payload` is its event without `session_metadata` |

A custom entry (`kind: "custom"`) carries `custom` and no `message`, so a
filter on `input.message.role` never matches it; a custom *message* has
role `custom`.

```rust
// one session's transcript, every role
iii.observe(
    Source::function("session::on-message-added")
        .filters(json!({ "input.session_id": { "$eq": session_id } }))
        .capture([Capture::Output]),
    "my-ui::on-message-added",
);

// one tenant's sessions appearing and going away
iii.observe(
    Source::function("session::on-created")
        .filters(json!({ "input.session_metadata.owner": { "$eq": "u_1" } }))
        .capture([Capture::Output]),
    "my-ui::on-session-created",
);
iii.observe(
    Source::function("session::on-deleted")
        .filters(json!({ "input.session_metadata.owner": { "$eq": "u_1" } }))
        .capture([Capture::Output]),
    "my-ui::on-session-deleted",
);

// every status change (a spinner per session)
iii.observe(
    Source::function("session::on-status-changed").capture([Capture::Output]),
    "my-ui::on-status-changed",
);
```

Calls are fire-and-forget and unordered, and an event can be lost (the
mutation is durable either way). A reload replays the current state, so the
same entry can arrive again. Reconcile message updates by `revision` (keep
the highest) and transcript order by the parent chain, never by arrival
order; recover with a read-back (`session::messages`, `session::get`).

### What the worker observes

- `configuration::on-updated`, filtered to the `configuration:updated`
  events of its own entry (`input.id`, `input.event_type`), with
  `session::on-config-change` as the target, which re-reads the entry and
  applies it.
- On a bridged instance, the main instance's `session::store::on-events`,
  with a relay function it registers on the main's engine
  (`session::bridge::recv::<uuid>`) as the target.

## Storage adapters

Two adapters, selected by an `adapter` block (a `name` plus a nested
`config`):

- **`fs`** (default) — one append-only JSONL file per session under
  `data_dir` (`<encoded_session_id>.jsonl`): typed `meta` / `entry` /
  `leaf` records, replayed last-wins on startup, file removed on
  session delete. This is the durable, single-instance setup. Every 30
  seconds, while it is connected to its engine, the worker looks for
  files that hold 16 MiB or more of superseded records, and more of
  them than live ones, and rewrites each with the live ones alone. An
  append is one `append` record (entry, leaf and metadata together)
  with a `commit` marker per committed entry; a build from before these
  record types skips them as malformed lines, so **do not roll back to
  an older session-manager once this version has written to a
  `data_dir`**: the entries appended since would not replay, and older
  metadata would return without an error.
- **`bridge`** — this instance keeps all domain logic (idempotency,
  revisions, branching, locks) but stores through a **main** instance
  running its own session-manager (`adapter name: fs`) on another iii
  engine, via the internal `session::store::*` protocol. A page read asks
  the main for the session's entry summaries and then only that page's
  entries (`session::store::list-entry-summaries`,
  `session::store::get-entries`). A main from before those functions
  answers `function_not_found`, and the bridge falls back to downloading
  the whole transcript (`session::store::list-entries`) once per request.
  Upgrade the main first to get page-sized reads. Attachments move in pieces
  of 1 MiB; to a main from before uploads in parts they go whole, as they
  did, and `session::upload-start` is `session/uploads_unavailable`. The main
  chooses every file's name, so that no two instances give the same one; what
  an older version on either side leaves possible is in
  [architecture/integration.md](architecture/integration.md) (§8).

Event propagation in a bridge topology: the main is the single fan-out
point. A bridged instance publishes each mutation's events to the main
(`session::store::publish-events`); the main calls its own event functions
and, once per event, its internal `session::store::on-events` with an
envelope, which every attached bridged instance observes; each bridge calls
its local event functions with the envelope's event, and iii applies its
local observers' filters. With several bridged instances attached to one
main, a mutation made anywhere calls every instance's event functions once.
(Consequence: an originator's own observers receive events after the round
trip through the main — the same fire-and-forget, unordered delivery as on
any instance.)

The `session::store::*` functions are deployment plumbing served only
by fs-mode instances — deny them to agents like every other mutating
surface.

## Configuration

Runtime settings live in the **`configuration` worker** under id
**`session-manager`**. At startup the worker registers its JSON Schema,
fetches the live, env-expanded value via `configuration::get`, and observes
`configuration::on-updated` (see What the worker observes) so changes apply
without a restart. Persisted values
default to `./data/configuration/session-manager.yaml` (the configuration
worker's `fs` adapter) — edit that file directly or call `configuration::set`
and the change propagates. `adapter` is an adjacently tagged enum, so the
console's worker-config form renders a variant picker (`fs` / `bridge`) and
only the selected adapter's `config` fields (`data_dir` / `index_cache_mb`,
or `url` / `timeout_ms`), plus the list limits — all as editable inputs.

```yaml
adapter:
  name: fs                                   # fs | bridge
  config:
    data_dir: data/session-manager           # relative to III_COMPOSE_DIR
    index_cache_mb: 64                       # heap for the session index cache

# adapter:
#   name: bridge
#   config:
#     url: ws://127.0.0.1:49134   # main engine WebSocket URL
#     timeout_ms: 5000            # per store/publish call timeout

default_list_limit: 50   # page size when list/messages omit `limit`
max_list_limit: 500      # hard cap on any requested `limit`
max_attachment_bytes: 52428800   # largest file of session::put-attachment
max_upload_bytes: 209715200      # largest file of session::upload-start
search_cache_mb: 64      # heap for session::search's cached text
```

**Reload policy.** Every field hot-reloads on `configuration:updated`, no
restart required. `default_list_limit` / `max_list_limit` swap the shared
snapshot the list/messages calls read, and `index_cache_mb` is set on the live
store. Any other change to the `adapter` (fs↔bridge, a new `data_dir`, a bridge
url/timeout) rebuilds the store and event plumbing and
swaps it in atomically; the new store's current state is then replayed through
the `session::on-*` event functions so open observers (the console
sidebar/transcript, the harness, ...) stay live without a refetch. A reload that cannot be built
(e.g. an unreadable `data_dir`, or a self-referential bridge `url`) keeps the
previous runtime (last-good) and is surfaced by `session::config-status`. An
invalid bridge `config` is still rejected at parse time, and at boot a
misconfigured bridge is fatal (it never silently falls back to a local fs store).
Switching `data_dir` or bridge `url` changes the backing storage immediately and
does not migrate existing sessions.

**One worker per `data_dir`.** Only one session-manager may use a folder at a
time, and it takes no lock on it. Two of them do not see each other's writes,
and each rewrites files: chats that the other one has open then fail to read
until it restarts, and what it writes meanwhile can be lost. This includes a
worker that still runs after its engine died: it rewrites no file by itself
while it has no engine, but stop it before another one starts on the folder.
To share chats between engines, use the `bridge` adapter.

**Index cache.** The `fs` store keeps, per cached session, where each entry
sits in its JSONL file and a short summary of it (parent, role, custom type),
plus the session's metadata. Message bodies are not cached: each request reads
the entries it returns from the file (the OS page cache keeps hot files fast).
`index_cache_mb` caps that cache in MiB of heap, counted per entry close to
what the allocator holds (within a few percent on a 925-session data dir).
Past it the least recently used sessions are dropped and read again on next
use; the session in use always stays, and a fork keeps its source cached until
it finishes (past the cap if need be), so writing the copy never makes it read
the source from disk again. It is not the whole process: request
buffers, the search cache and the allocator's free memory come on top.

**Whole-session passes.** With the `fs` adapter, building a session's search
text, forking a session and checking whether an attachment is still referenced
read the transcript a chunk at a time, never the whole session at once: a chunk
targets 4 MiB of stored entries, and an entry larger than that is read by
itself. The `bridge` adapter reads the session in one call, since each call is
a round trip to the main. On a 925-session data dir (`fs`) this cut
the peak of forking the largest session (66 MB file) from +119 MB to +27 MB of
heap, with the same speed.

**Search cache.** `search_cache_mb` (default 64) caps the heap that
`session::search` keeps per session: its list of words, and the text of its
user and assistant messages, compressed. Past the cap the texts of the
sessions that changed longest ago are dropped. Their lists of words stay, so a
search reads only those of them again that hold every word it looks for; whole
sessions are dropped last. A lowered cap applies on the next search. On a
1,263-session data dir (111 MB of text) warm searches of every session took
1.1-1.7 s at 64 MB, where all of it fits, and 6.6 s at 44 MB. The first search
after a start reads the transcripts, four at a time.

**First boot.** When no value is stored yet for id `session-manager`, the worker
registers [`WorkerConfig::default()`](src/config.rs) as `initial_value`.
Optionally pass `--config <path>` to seed from a YAML file instead (one-time,
never overwrites an existing stored value). `${VAR:default}` placeholders in
stored values are expanded by the configuration worker on every read.

## Local development & testing

```bash
cargo run --release -- --url ws://127.0.0.1:49134
cargo test                       # unit + manifest + BDD (engine scenarios self-skip)
cargo test --test bdd -- --tags @pure    # no engine required
III_ENGINE_WS_URL=ws://127.0.0.1:<port> cargo test --test bdd -- --tags @engine
                                 # requires a running `iii` with no session-manager
```

The @engine scenarios register their own session-manager surface on the engine
`III_ENGINE_WS_URL` names (no default: unset, they skip), so they skip
an engine that already runs session-manager, or whose workers or functions
cannot be listed, rather than write into its store: point them at a bare engine
on a free port. The check is repeated before every @engine scenario (a
session-manager that takes the ids after an engine restart skips the rest of the
run); a takeover in the middle of a scenario can still reach the rest of that
scenario.

The BDD suite under [`tests/features/`](tests/features) is the
behavioural contract: @pure scenarios drive the production handlers
against a real fs store over a tempdir with deterministic ids/clock
(including restart-replay scenarios); @engine scenarios drive the same
code over a live engine, including JSONL persistence readbacks, real
observers with filters, and full bridge propagation (two bridged instances
+ the main, asserting who received what, exactly once).

## Architecture documentation

Deep documentation lives in [`architecture/`](architecture):
[`architecture/integration.md`](architecture/integration.md) is the
self-contained handoff contract for workers that build on this one
(functions, events, filters, error codes, patterns, topologies);
[`architecture/internals.md`](architecture/internals.md) is the
maintainer deep-dive (module map, invariants, storage formats, event
pipeline, testing architecture).
