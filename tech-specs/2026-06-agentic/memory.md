# memory

> **Status (2026-10-29):** a design record written for iii 0.25 and earlier,
> when an event was a trigger type that consumers bound with `registerTrigger`
> and functions were invoked with `trigger`. iii 0.26 removes triggers: an
> event is a private function its worker calls when the event happens, a
> consumer observes it with `iii.observe`, and functions are invoked with
> `iii.call`. The function each trigger type became is listed in
> [`2026-10-observe-v2/functions.md`](../2026-10-observe-v2/functions.md).
> This document is kept as written.

Durable cross-session agent memory: named **banks** of always-injected markdown **rules** and
auto-extracted **memories**, with hybrid recall. Fills the slot the context-manager spec reserves —
context-manager compresses one history for one turn; this worker is the durable cross-session
sibling. Memory acts visibly, not magically: everything is a plain file you can open, a function
you can call, and an event you can watch.

## Definition

Two record kinds per bank, chosen by durability semantics:

- **Rules** (`rules/<name>.md`) — markdown documents injected whole into the system prompt for
  sessions using the bank: rendered on a session's first step and sent verbatim after that (the
  prefix a model reasoned under never changes); a later change reaches a running session as one
  appended `<memory update="rules">` message that overrides the frozen section. Guaranteed
  presence; use for what must always hold (writing style, coding conventions, answer format,
  project constants). Bounded by `max_rule_chars` with a visible truncation marker; the marker
  counts the hidden lines and names `memory::rule::list {"bank":"<bank>"}` to read them. The
  auto-managed `learned` rule is also capped by `learned_max_chars` (default 3000, measured as
  injected; `0` turns the cap off): a write past it moves the oldest lines to memories tagged
  `demoted-rule`, saved before the rule is rewritten, and the newest line always stays.
- **Memories** (`memories.jsonl`) — one-line records recalled on demand, ranked against the current
  question. Append-only full-record log: fsync before RAM, last-wins replay by id, updates append
  revisions, deletes append tombstones. Content-fingerprinted ids (`fp` + FNV-1a of normalized
  text) make re-observation reinforce (`corroboration += 1`) instead of duplicating; a save from
  inside a turn never adds corroboration (only the user restating it does).

Bank selection: turn metadata `memory_bank` → session metadata `memory_bank` → configured
`default_bank`. A session-lookup failure injects nothing new (the frozen section stays) — never a
cross-bank fallback. A mid-session bank switch arrives as an appended update; the earlier bank's
section and recalled memories stay visible in the transcript.

Recall fuses BM25 (unicode tokenizer, CJK bigrams) + entity match + corroboration + pinned bonus +
recency half-life, plus a semantic cosine signal against per-bank vector sidecars when
`router::embed` has an embed-capable provider. Zero LLM at query time; responses name the
retrieval mode that actually ran (`bm25-entity` vs `bm25-entity-semantic`) — degradation is
explicit. An embedded query also reports `vector_coverage {covered, live}`: how many of the bank's
live memories have a vector in the query's model.

## Standalone use

`iii trigger compose::add worker=memory`. The default bank materializes on first use. Without `llm-router`,
extraction degrades to explicit `memory::save` calls; without the harness, the full RPC surface
still works (the hook bindings just never fire). Every public function doubles as a REST route via
the `http` worker.

## Capture pipeline

One LLM call per completed turn, off the hot path:

1. `harness::turn-completed` enqueues one durable extraction job (`engine::queue::enqueue` in the
   worker's own namespace, receipt-id deduped per turn; inline spawn fallback, one WARN per outage,
   when no queue worker answers there).
2. The job walks `session::messages` incrementally — a per-session cursor in the `state` worker
   (scope `memory_cursor`) means each pass reads only messages newer than the last pass. The cursor
   advances only after every durable write lands; commit failures propagate so the queue retries
   (fingerprints keep retries idempotent).
3. One `router::complete` call classifies each extracted item as a **memory** (durable information about
   the user/projects/world) or a **rule** (standing instruction about how the assistant should behave).
   Memories are saved ADD-only, each with its source: the session and the first and last entry of
   the run it came from, so the span can be read again. Rule-kind items append to the bank's
   auto-managed `learned` rule, fingerprint-deduped, capped per pass (`rule_learning_enabled` to disable). A rule the user
   states again moves to the newest line. Past `learned_max_chars` the oldest lines are demoted
   to memories, recalled like any other memory. Hand-authored rules are never touched by any
   automatic path.

Embeddings are derived data: `vectors.jsonl` sidecars carry the embedded text and the model
`router::embed` reported for it. A text edit, a retirement, or a change of the reported model (a
newly pinned `embedding_model`, or the provider's default changing) invalidates the vector;
reinforcement, pins, and tag edits do not. Recall compares a query only with vectors of exactly
the model reported for that query. Background backfill — on save, edit, and extraction, plus a sweep every
minute — re-embeds through `router::embed`. While it runs, recall reports `covered < live`, so a
caller that needs every memory reachable (consolidation) can wait. Loss of a sidecar costs a
re-embed, never memory integrity.

## Functions

Consumer-facing:

- `memory::save` — explicit save; fingerprinted, and a repeat from outside a turn reinforces. A
  repeat from inside a turn adds no corroboration: it refreshes the stated time of the turn's own
  note and leaves any other memory unchanged.
- `memory::get` / `memory::list` / `memory::update` / `memory::delete` / `memory::pin` — memory
  CRUD; delete tombstones, update bumps a revision, pinned records are shown on every turn of
  their bank and are untouchable by every automatic path. Only a person pins (console, REST or
  CLI); a pin from inside a turn is refused.
- `memory::recall` — rank a bank's memories against a query with the injection hook's exact
  scorer; a query matching a superseded memory's words returns the live memory that replaced
  it, never the retired text (the raw `lexical` and `semantic` modes do not);
  `include_superseded` ranks history too.
- `memory::preview` — the full injection dry-run: the system-prompt memory section (rules,
  budgets, truncation markers), the memories a turn would be handed post ambient floor and token
  budget, and the appended message verbatim. Shares the hook's code, so it cannot drift.
- `memory::bank::create` / `memory::bank::list` / `memory::bank::delete` — named scopes; delete
  moves the folder to `.trash/` (recoverable).
- `memory::rule::list` / `memory::rule::set` — the always-injected markdown rules; empty content
  removes a rule (an empty set against a nonexistent bank is a no-op). `list` returns content
  redacted, as it is injected. `set` takes an optional `expected`, the content as last read; the
  write is refused with `rule_changed` (`invalid_input`) when the rule holds anything else by
  then, and `""` means the rule must not exist yet.
- `memory::tags` — distinct tags across a bank's live memories with counts. Tags are topical
  labels for filtering WITHIN a bank (set on save/update, suggested by extraction); `memory::list`
  and `memory::recall` accept a `tag` filter. Organization, not ranking.
- `memory::supersede` — retire one memory in favor of another: tombstone with a `superseded_by`
  pointer, never a plain delete. The consolidation seam; pinned memories cannot be superseded.
  Agent-denied by default.
- `memory::doctor` — real save→recall→trash roundtrip plus sibling reachability; names degraded
  states instead of a bare process-up health. Its `extraction` field reports what extraction spent
  (model calls, tokens, the router's cost) and wrote since boot; a draining backlog is not a failure.
- `memory::reload` — drop RAM state and re-read every bank from disk (the recovery hatch after
  hand-editing files).

Internal (denied by the suggested policy; the worker also refuses a direct call of
`memory::on-turn-completed`, `memory::extract-job` and `memory::on-session-deleted`, see Security):

- `memory::hook::pre-generate` — harness injection hook.
- `memory::hook::pre-prompt` — the same for a chat another harness runs, with
  `other_agents` on and `local_only` off. Answers only its own observer.
- `memory::on-turn-completed` / `memory::extract-job` — capture pipeline.
- `memory::on-session-deleted` — extraction-cursor GC.
- `memory::on-config-change` — configuration hot reload (store reopen on `data_dir` change,
  last-good on failure).
- `memory::transcript` — the source lines of one memory, read from session-manager and redacted
  and cut as extraction reads them; a missing or unreadable source is a `missing` reason, never
  raw text. The reader for memory-consolidate's verify tier.
- `memory::correct` — replace a memory its source contradicts: the new record (old provenance and
  statement date, plus `correction_reason`) and the old record's tombstone in one append, guarded
  by `expected_memory`. Pinned and edited records are never corrected.

## Triggers

### Trigger types emitted

- **`memory::item-changed`** — a memory was created / updated / superseded / deleted. Payload:
  `{ event_type, bank, memory }`. Filterable by `bank` in the binding config.
- **`memory::bank-changed`** — a bank was created / trashed, or its rules changed. Payload:
  `{ event_type, bank }`.

Consoles and live views bind these instead of polling; delivery is fire-and-forget,
at-least-once, unordered.

### Triggers bound

- `harness::hook::pre-generate` (priority 100, `on_error: fail_open`) — injects the bank's rules
  into the system prompt once per session (frozen on its first step, then verbatim) and, on each
  turn's first step only, ONE appended message: the bank's pinned memories first, a turn with no
  query included (the same layer rules as recall; at most `pinned_limit` = 5 lines within
  `pinned_max_chars` = 1,000 characters, the most recently updated first, the rest named in
  `memory_pinned_skipped`; outside recall's slots and budget, never told twice, and not sent again
  while the window shows them), then up to `recall_limit` recalled memories (the
  harness persists appended messages and replays them on later steps). A rules change, a bank
  switch or memory turned off appends one update message instead of editing the prompt; whether
  one is due is read from the window the step sends (its newest rules update, else the frozen
  section), so a lost or compacted-away update is re-sent and a delivered one never is. Hook
  annotations (`memory_bank`, `memory_recalled`, `memory_ids` (pinned lines first), `memory_rules`,
  `memory_rules_truncated`, `memory_rules_updated`, `memory_retrieval`, `memory_recall`,
  `memory_recall_skip_reason`, `memory_pinned_skipped`, `memory_injected_chars`) land on the entry
  origin — which bank and which memories fed a turn is product surface, not plumbing.
- `harness::turn-completed` — spawns the extraction pass.
- `session::deleted` — drops the session's extraction cursor.
- `durable:subscriber` on queue `memory-extraction` — durable extraction jobs with retries + DLQ.

A boot-order safety net polls `engine::triggers::info` and re-requests each binding until live:
in an orderly startup wave the trigger-type owners (harness, session-manager, queue) may register
after this worker.

## Storage

```text
<data_dir>/<bank>/bank.yaml         # description
<data_dir>/<bank>/rules/*.md        # always-injected markdown rules
<data_dir>/<bank>/memories.jsonl    # append-only memory log (full records)
<data_dir>/<bank>/vectors.jsonl     # derived embedding sidecar (rebuildable)
<data_dir>/.trash/<bank>-<ms>/      # trashed banks (never destroyed)
```

Crash-safety by construction: every mutation appends one fsynced line before touching RAM; the
search index is RAM-only, rebuilt at boot, so store and index cannot diverge. An unwritable
`data_dir` is boot-fatal — memory must never silently run in RAM.

## Security

The worker refuses its human-owned functions from inside an agent turn: bank create and delete,
`memory::rule::set`, `memory::supersede`, `memory::correct`, `memory::transcript` and
`memory::reload` answer a call carrying turn baggage (`iii.session.id`) with `forbidden` — the
always-injected rules shape every future turn's system prompt, so writing them is a privileged
operation. A save, update or delete from inside a turn is held to the agent's own note: a user's
session or its sub-agent only, the turn's own bank, no pin, no `user` entity or `demoted-rule`
tag, 3 to 500 characters, at most `max_memories_per_turn` new notes per turn; an update edits
only such a note, and a pinned memory is neither updated nor deleted (memory/README.md
§ Permissions). The baggage is caller-supplied and not attested, so a call that leaves the turn
without it arrives as a human's. `memory/iii-permissions.yaml` is a suggested policy for
deployments that run a policy worker, and nothing loads it at run time: agents get
`memory::recall`, `memory::save`, `memory::get`, `memory::list`, `memory::update`,
`memory::delete`; `memory::pin`, the functions above and the hook/pipeline internals are denied.
The worker itself refuses three internals with `forbidden`:
`memory::on-turn-completed` and `memory::on-session-deleted` run only when this worker's own
observer delivers them, and `memory::extract-job` runs only a job this worker queued: it holds each
job it puts on the queue until the job succeeds, so a direct call, or a job another caller enqueues
or publishes, is refused. `memory::hook::pre-generate` and
`memory::hook::pre-prompt` record a turn's bank only from their observer's delivery;
`memory::on-config-change` and `memory::rest` rely on the policy alone.

## The memory family

Memory follows the same decomposition as `llm-router` + its provider workers: a family of narrow
siblings over one on-disk contract, not a monolith with modes.

- **`memory`** (this spec) — banks, rules, memories: storage, injection, capture, recall, trigger
  types. Owns the files and the wire surface; runs no scheduler.
- **`memory-consolidate`** — background hygiene on the engine's cron trigger infrastructure (an
  hourly heartbeat tick; the pass runs only when `interval_hours` elapsed) with catch-up-on-boot
  semantics (last completed pass persisted in the state worker; a pass missed while down runs
  shortly after boot, via a backstop loop that also covers cron-less rigs): deterministic dedup of near-duplicate memories (normalized-text or token-set equality;
  one differing word never merges), survivor = pinned > not an agent's note (confidence `stated`
  with a `source.turn_id`) > corroboration > oldest. An unpinned agent's note never retires a
  memory that is not one (the semantic tier swaps such a merge and refuses such a supersede), and
  a merge from an agent's note or a `demoted-rule` line does not reinforce the survivor. Strictly
  supersede-only through `memory::supersede` + `memory::save` (+ `memory::correct` for the verify
  tier), never touches pinned records; every change lands as a `memory::item-changed` event. `dry_run` plans without writing;
  `max_supersedes_per_run` and `max_llm_calls_per_run` cap a pass. Promotion of corroborated clusters toward rules is its
  An optional LLM tier (`llm_assist_enabled`, off by default) runs after the deterministic pass:
  one `router::complete` judge per bank confirms which reorder groups really are equivalent
  (merged through the same seam) and promotes standing instructions observed
  `promote_corroboration_threshold`+ times (never an agent's note or a `demoted-rule` line) into
  the bank's `learned` rule — append-only,
  fingerprint-deduped, and the judge can only act on candidates it was offered. The judge sees
  the `learned` lines in force and lists a candidate one of them already states as `covered`
  instead of promoting it. Promoted and covered ids are kept in the state worker
  (`promoted:{bank}`), so they are not offered again. The write carries `expected` and merges
  again on `rule_changed`, up to three tries; an older memory worker ignores `expected`.
  An opt-in verify tier (`verify_enabled`, off by default) runs last. It reads each note's source
  through `memory::transcript` and asks one judge call per note whether the transcript
  contradicts it. Inferred notes, agent-saved notes and earlier corrections go first, then plain
  extracted notes, up to `verify_max_per_run` (20) per bank per pass, with a two-lane cursor in
  the state worker. A correction is written through `memory::correct` only when the judge's quote
  is in a user or assistant line and every number of the corrected text is in those lines'
  message text or in the note itself (a resolved date may stay, a new number may not). Old records without a
  span, reinforced notes and unreadable sources are skipped and counted, never retried.
  Installable, stoppable, and removable without touching stored memory.

The seam is the store's append-only contract: any sibling that mutates memory goes through the
same `memory::*` functions and the same last-wins replay, so the family shares one durability
story.

Why this split and not finer: an earlier decomposition had store, recall, and hook-observer as
three workers, but all three share the hot in-RAM index — separating them puts a wire hop on the
pre-generate path or duplicates the index per process. They fused into this worker; consolidation
stays a sibling precisely because it is the one concern that never needs the hot index. The other
planned concerns became reuse instead of new workers: transcripts (session-manager), extraction
and embeddings (llm-router + providers), cursors (state), durable jobs (queue), REST (http),
configuration (configuration worker).

## Boundaries

- Not per-turn context compression (context-manager) and not a transcript store (session-manager);
  every extracted memory carries provenance pointing back at its source session and the first
  and last entry of its span.
- Consolidation (dedup/merge/promote across memories) belongs to the `memory-consolidate` sibling
  (see the family section) — this worker never grows a scheduler.
- Extraction never rewrites or deletes existing records; pinned records are untouchable by every
  automatic path including rule learning.
