---
name: memory
tags: memory, banks, rules, recall, cross-session, pinning
description: >-
  Durable cross-session memory: named banks of always-injected markdown rules
  and auto-extracted memories with hybrid recall, and search of past
  conversations. Reach for it when the user asks you to remember, forget, or
  inspect what is remembered, or points at something said in an earlier chat.
---

# memory

The session's bank injects its rules and relevant memories into your context
each turn. Later sessions in the bank start with only what is recalled from it,
and the `# Memory` header says which case applies to yours:

- **Captured** (the user's own session, extraction on, on a turn the harness
  reports with no parent): new memories are extracted in the background after
  each turn, and standing instructions (style directives, workflow
  corrections) graduate into the bank's auto-managed `learned` rule on their
  own. Past `learned_max_chars` its oldest lines move back to memories tagged
  `demoted-rule`; a line still in `learned` that the user states again moves
  to the newest position. When the user asks you to remember something,
  acknowledge it — no save call is needed. With `agent_notes_in_captured` on,
  the header also asks you to save, with `memory::save`, a verified finding a
  later session needs that your messages do not state (extraction reads your
  messages, not function results); most turns need no note.
- **Not captured** (a sub-agent's turn: its session has a parent, or the
  harness reports a parent for the turn; or extraction off): nothing is saved
  automatically. If `memory::save` is available to you, save short notes of
  what a later session would need with it.
- **Scripted** (an automation or e2e run): nothing is saved automatically, and
  the header does not ask you to save. A scripted run does not write into the
  user's memory: its saves, updates and deletes are refused. An automation run
  (a workflow node, a kanban dispatch, a sentinel investigation and the like,
  or a sub-agent of one) is given the rules and pinned memories only, nothing
  recalled, unless `recall_in_automation` is on; its header says so. Call
  `memory::recall` when the task needs a memory.

The memories you are given are only the closest matches to the latest message,
not the whole bank: if the task needs something they miss, call
`memory::recall` with a sharper query.

**Rules** are markdown documents injected whole into the system prompt on every
turn (`memory::rule::*`, on disk under the bank's `rules/` folder). **Memories**
are recalled records, ranked against the current question
(`memory::save/list/recall`). Durable identity-grade guidance belongs in a
rule; point-in-time information belongs in memories.

## When to Use

- The header asks you to save — if `memory::save` is available to you, save
  what a later session would need: `memory::save { "text": "..." }`, one
  self-contained sentence of 3 to 500 characters each. Of what you find out,
  save only what you found by running a command or a test, or reading or
  changing the code: never a guess, nor what a wiki or other generated docs
  say, even in the repository (reading those is not reading the code). It is
  your note: it lands in your session's bank with your session and turn as its
  source, at most `max_memories_per_turn` new notes per turn; re-saving never
  duplicates and does not make a memory more certain: only the user restating
  it does.
- The user asks you to remember something (not in a scripted run) — in a
  captured session acknowledge it: extraction saves it after the turn, and no
  save call is needed. Where the header asks you to save, save it as a note.
  Pinning, another bank and the `user` entity are the user's actions on the
  console's memory page, refused from inside a turn: when the user wants it
  kept for good, tell them to pin it there. A pinned memory is shown at the
  top of the `<memory>` message on every turn of its bank, whatever the turn
  asks (the 5 most recently updated, within 1,000 characters, by default).
- The user asks what you remember about a topic — `memory::recall { "query": "..." }`
  ranks the bank's memories for it. A turn is given fewer: only the hits with
  evidence, one line per fact and the newer of a stated change;
  `memory::preview` shows exactly what a turn on that topic would be given.
  A turn recalls on the user's message (or the earlier one it continues);
  a notification turn recalls nothing (only the pinned memories go in), so
  call `memory::recall` when one needs it.
- Recall found nothing and the user says they told you before —
  `memory::conversations { "query": "..." }` searches this bank's past
  conversations, one dated line per session.
  Archived chats are left out unless you ask for `archived: "any"` or `"only"`.
  Use 2 to 5 distinctive words:
  every word must match, so with no lines try one word at a time. The line is
  often not the one with the answer: call it again with that line's
  `{ "session_id": "...", "entry_id": "..." }` to read the conversation around
  it. Lines are quotes, not memories: verify them, and `memory::save` what
  should be kept. From a turn it reads only your session's bank.
- The user asks to forget something — find it via recall/list, then
  `memory::delete` it (a recoverable tombstone), with the `bank` recall
  returned for it. A pinned memory is the user's to delete on the memory page.
- The user corrects something — in a captured session acknowledge it:
  extraction supersedes the old memory. Elsewhere `memory::delete` the wrong
  memory and save the corrected note. `memory::update` revises only a note
  saved from a turn, never a pinned one. A save or an update refused with
  `memory_retired` names the live memory that replaced it: act on that one.
- The user wants a style or convention enforced everywhere — in a captured
  session acknowledge it: a standing instruction graduates into `learned`.
  Hand-written rules are the user's to edit on the console's memory page; rule
  writes are refused from inside a turn.
- The user asks you never to remember something — `memory::delete` what is
  already stored (find it via `memory::recall` or `memory::list`), and tell
  them that keeping it out for good takes a rule they add on the memory page.
- Separate contexts deserve separate banks (`blog` vs `coding`): the user picks
  a session's bank in the console composer's bank picker and creates banks on
  the console's memory page. You do neither from inside a turn: tell them which
  bank to pick. Calls
  without `bank` act on your session's bank (the one named in your `# Memory`
  header; a sub-agent shares its parent's). A save or an update acts only on
  that bank, so leave `bank` out of them; a read may name another bank.
- Memory seems absent — `memory::doctor {}` runs a real save→recall roundtrip
  and names what is degraded: a sibling (router, session-manager, state),
  embeddings, or extraction passes that keep failing. Its `extraction` reports
  calls, tokens and cost since boot, and in `unsourced_values` the numbers in
  extracted memories that their excerpt never wrote.

## Boundaries

- Not a transcript store: conversations live in session-manager; memory
  keeps distilled records that point back at their source session and the
  entries they came from, and `memory::conversations` searches them there,
  redacted, without keeping a copy.
- Not per-turn context compression: that is context-manager's job. This worker
  is the durable cross-session sibling.
- Deletes are tombstones and bank deletion moves to `.trash/` — nothing is
  destroyed; `include_superseded: true` on list/recall shows history.
- Extraction never edits a memory in place: a restatement reinforces the
  known memory, and a correction supersedes it (a recoverable tombstone;
  pinned memories are never touched). Wider dedup/merge/promote hygiene
  belongs to the `memory-consolidate` sibling worker. Its opt-in verify tier
  may replace a note its source transcript contradicts; the old note stays
  visible with `include_superseded: true`.
- Extraction reads only what arrived after the session's confirmed cursor,
  at most 4 runs per pass; the rest retries from the last confirmed run. A
  redelivered job adds no second revision (each effect is appended with a
  source receipt). A long user message is read whole up to 80,000 bytes
  (past that, its head and tail); any other line past 2,000 bytes keeps
  its head and tail. A long message never blocks the turns after it. Item events are
  best-effort, at most once. Deleting a session or trashing a bank purges
  its in-flight extraction state.
- Injection is bounded (`max_rule_chars`, `learned_max_chars`,
  `recall_budget_tokens`, `pinned_limit`, `pinned_max_chars`) — an
  over-budget rule is truncated visibly, never silently dropped: its marker
  counts the hidden lines; read them with `memory::rule::list { "bank": "<bank>" }`,
  the bank the marker names. Pinned memories past their cap are named by id
  in the step's `memory_pinned_skipped`; read one with `memory::get`.
- Recalled memories are dated by when their fact was last stated; trust a
  newer memory over an older one that contradicts it. Dated events are stored
  with absolute dates. A memory that names a ticket, a pull request or a
  commit, or is tagged `transient`, stops being given to turns 7 days after it
  was stated (a pinned one never); `memory::list` and `memory::get` still
  return it. With a kanban worker, one whose tickets are all done or canceled
  on the board stops at once, and comes back if a ticket reopens. A ticket,
  pull request or commit line is retired 30 days after it was stated by
  default (`retire_expired_after_days`): tombstoned like a delete, unless
  tagged `transient` or stating a change ("now", "moved").

## Functions

- `memory::save` — explicit save; content-fingerprinted, a repeat from a turn
  adds no corroboration;
  from a turn it is your note in your session's bank (3 to 500 characters, at
  most `max_memories_per_turn` per turn), and a pin, another bank, the `user`
  entity and the `demoted-rule` tag are refused.
- `memory::get / list / update / delete / pin` — memory CRUD; delete tombstones,
  update bumps a revision, pinned records are shown on every turn and are
  untouchable by automatic paths.
  From a turn, update revises only a note saved from a turn that no person
  confirmed or reworded since, delete refuses a pinned memory, and
  `memory::pin` is refused.
- `memory::recall` — rank a bank's memories against a query (the injection
  hook's exact scorer); response names the retrieval mode that ran; `tag`
  narrows to one label. A query matching a superseded memory's words returns
  the live memory that replaced it, never the retired text (the raw `mode:
  lexical | semantic` arms do not). When the query was embedded,
  `vector_coverage {covered, live}` counts the bank's live memories the semantic signal can
  reach; `covered < live` means some vectors have not landed yet.
- `memory::conversations` — quote a bank's past conversations: up to
  `limit` (default 5, at most 10) redacted user and assistant lines, one per
  session. Every query word matches somewhere in the session's messages of
  that bank (as a word's start or a typo away), but the line, its best
  message, may hold only some of them. With a line's `session_id` and
  `entry_id` instead of `query`: that conversation in order, up to 12,000
  characters, the user's messages kept first, then the replies nearest the
  line, each cut to 500. Never from your own session, a sub-agent or function
  results. A bank created again under a deleted bank's name finds only
  messages written after its latest deletion, and reads around none.
  `retrieval: session-search-unavailable` means no answer, not no match.
- `memory::preview` — the FULL injection dry-run for a hypothetical chat
  message: the system-prompt rules section, the memories a turn would be
  handed (its pinned ones first, then those past the relevance cut and token
  budget), and the appended message verbatim; `explain: true` adds the words
  that brought each one (`by`) and up to 20 that came close and are not told
  (`left_out`, each with why), and `by_words: true` matches by words alone,
  so the message goes to no embedding model;
  naming a directory's bank (`<name>-<6 hex>`) previews it with
  `default_bank` read under it, as its turns get it.
- `memory::tags` — a bank's distinct tags with counts. Add `tags` on save
  when the user wants memories organized within a bank.
- `memory::bank::list` — named memory scopes with their counts; `vectors`
  below `memories` means backfill has work left, and `largest_entity`,
  `entities_over_link` and `entities_over_pool` give the bank's shape.
  Creating or deleting one (`memory::bank::create / delete`, delete trashes)
  is a human-owned surface, refused from inside a turn.
- `memory::rule::list` — the bank's always-injected markdown rules, redacted
  as injected; writing one (`memory::rule::set`) is a human-owned surface,
  refused from inside a turn. A `set` with `expected` (the content as last
  listed; `""` to create only) is refused with `rule_changed` when the rule
  changed since: list again and merge.
- `memory::supersede` — retire one memory in favor of another (tombstone +
  pointer); the consolidation seam, refused from inside a turn. `reinforce`
  makes it a merge; `reason` rides the `memory::on-item-changed` events.
- `memory::correct`, `memory::transcript`, `memory::journal`, `memory::move`,
  `memory::restore` — a person's pages in the iii app and memory-consolidate
  use them; all refused from inside a turn. Point the user to the Memory
  page to move a memory, read what was learnt by day, or take a change back.
- `memory::doctor` — end-to-end self-test plus sibling, embeddings, vector
  coverage (with the error stalling a bank's backfill) and extraction
  health; `extraction` reports calls, tokens and cost since boot.
- `memory::providers` — where extraction and embeddings send data: provider,
  model, why that one, `local` / `remote` / `unknown` (take it as remote),
  what blocks it and its latest failure; `other_senders` are workers the mode
  does not cover. Calls no provider. Blocked by `local_only`, capture is off
  and recall is lexical-only: tell the user, never turn the mode off for them,
  here or through `configuration::set`.
- `memory::local-only` — the person's switch for that mode in the iii app;
  refused from inside a turn.
- `memory::reload` — re-read every bank from disk after hand-editing files;
  refused from inside a turn.

## Observing changes

The worker hosts two change functions; observe them for live views instead of
polling `memory::list` / `memory::bank::list`.

1. **What they carry** — `memory::on-item-changed` is called on every memory
   create / update / supersede / delete and returns
   `{ event_type, bank, memory, reason? }`; `memory::on-bank-changed` is
   called on bank create / trash and rule changes and returns
   `{ event_type, bank }`. A consumer that mutates memory already has the new
   record in its return payload — observe only when you need changes made by
   OTHERS (extraction, other sessions, the console).
2. **When to observe** — a UI or index that must stay current with background
   extraction; a worker reacting to new memories in a specific bank (filter
   on `input.bank`).
3. **How to observe** — neither function takes args; select calls with
   filters: `harness::observe { "function_id": "memory::on-item-changed",
   "filters": { "input.bank": { "$eq": "blog" } }, "once": false, "lifecycle":
   { "expires_in_ms": 3600000 } }` notifies this session on each change for an
   hour, and a `target: { "function_id": ... }` calls that function
   instead. Delivery is fire-and-forget and unordered.
