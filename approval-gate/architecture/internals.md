# approval-gate internals

For maintainers changing this worker. The integration contract lives in
[integration.md](integration.md); spec authority is
[tech-specs/2026-06-agentic/approval-gate.md](../../tech-specs/2026-06-agentic/approval-gate.md).

## Module map

| Module | Responsibility |
|---|---|
| `types.rs` | Every wire type (serde + schemars), id validation (`/` is the reserved key separator), `metadata_matches` subset-equality. |
| `state.rs` / `harness.rs` / `session.rs` | Thin per-target `iii.call` wrappers (state kv, `harness::function::resolve`, `session::get`). No transport abstraction; tests run against a real engine via `testkit/engine.rs`. |
| `decision.rs` | **Pure** evaluation order (no I/O): human-only prefix check, mode/allow-list short-circuits, `*`-glob matching. |
| `ladder.rs` | The decision ladder over one config + settings snapshot (`decide`), shared by `approval::gate` and `approval::evaluate` so the probe cannot drift from the hook. Returns allow / deny / hold with the cause; writes nothing. |
| `policy.rs` | The optional policy function: the contract lookup and request shape (args whole but for credentials, see `credentials.rs`), reply parsing (only `decision` is strict) and the clipping of its text, a constraint value dropped when its field names a credential, the `PolicyClient` seam (the engine client in production, a fake in `ladder`'s unit tests). |
| `credentials.rs` | Which argument values the policy may see: values under credential-named keys and values the called function's request schema marks `writeOnly` (through `$ref`, `allOf` / `anyOf` / `oneOf`, nesting and arrays) are replaced, every value when the schema could not be read. |
| `permissions/` | Inline rule compiler + evaluator (first match wins; no match → hold). Built-in default: deny `approval::*` only. |
| `denial.rs` | `DenialEnvelope` assembly + text rendering; reason strings ported verbatim from the prior art. |
| `redact.rs` | Recursive argument redaction for the excerpt, and `redact_secrets`, which replaces only the values under credential-named keys for the policy. Both use the same credential names (case and `-` / `_` ignored). |
| `settings.rs` | Effective-settings computation, lazy seeding, immutable mutation helpers, tolerant vs strict reads. |
| `pending.rs` | Inbox record store: `get`/`put`/`list_all` and **`delete_with_gate`** — the single deletion helper. |
| `receipts.rs` | Approval receipts: `canonical_json` / `arguments_digest` (the digest the receipt is keyed on), `for_allow`, and the in-memory `ReceiptStore` (`issue` returning an `Issued` guard that withdraws on drop, `consume`, `purge`). |
| `held.rs` | `HeldCalls`: the gate's own copy of each held `function` call (arguments, digest, excerpt, `held_by`), once per pair of ids, bounded by age and count; `agrees` and `shown` for receipts and the inbox. |
| `deciders.rs` | Who may decide: `caller_name` (the engine-stamped `caller.worker_name`), `admits` against the configuration's `deciders` (an entry ending in `:` is a prefix; `harness`, `mcp-server`, `iii-engine` and any `rbac-proxy:…` name never: `never_decides`), `check` for the configuration and `warn_on_prefixes`. `functions::register` runs `require_decider` before the seven decision handlers (`DECISION_IDS`). |
| `config.rs` | The single `WorkerConfig` (Path B): serde + schemars schema, `from_yaml`/`from_json` (parse, then the checks serde cannot express)/`to_json`/`json_schema` and `permissions()` (compiles the inline `rules`). |
| `configuration.rs` | `configuration` worker integration: `register_config` / `fetch_config`, the `ConfigCell` snapshot, `reloadable`, the typed, re-fetching `approval::on-config-change` handler and its observer of `configuration::on-updated`, and the fixed observers of the harness hook functions. |
| `events.rs` | The two event functions (private, handler returns the event), the `EventSink` trait + `Emitter` (Void-action calls, made only while observed). |
| `functions/` | One file per `approval::*` function; `mod.rs` holds `Deps` and the typed registration helper. |
| `main.rs` | Boot order: register+fetch config (fatal) → event functions → functions → hook/session observers → `observe_config_changes` (last). |

Every handler takes `Deps { iii, sink, config }` — a `ConfigCell` it snapshots
once per call via `deps.config().await` — and reaches siblings
through the thin wrapper modules. Pure-logic modules are unit-tested with no
engine; the `approval::*` handlers are driven against a real spawned engine
via `testkit::engine` (see Testing).

## The gate's control flow (`functions/gate.rs`)

The hook **never returns an error**: every failure mode resolves to a
fail-closed `deny` (the harness's `on_error: fail_closed` would read an
exception the same way, but an explicit deny carries a reason the model can
adapt to).

1. No `call` payload, or `/` / empty `session_id` / `call.id` → deny (a call
   whose ids can't key a pending record can never be held).
2. Human-only: `function_id` starts with `approval::` → deny
   `human_only_function`. (`configuration::*` is not human-only; its writes
   are denied by the floor guard in step 4 while a floor is set.) Runs **before** the settings snapshot, even
   under `full` — self-escalation defense. (Deliberately broader than the
   prior art's six-id list.)
3. **One** config + settings snapshot: `deps.config().await` for the live
   `WorkerConfig`, then `state::get approval_settings/<sid>` (tolerant — an
   outage degrades to configuration defaults, which never widen beyond what the
   operator configured). Between the two, only with a `policy` configured: a
   pending record for this `function_call_id` already exists (a redelivered
   at-least-once step) → **hold** again, before anything below runs, so a
   redelivered step does not ask the policy twice and a second answer cannot
   release a call a person has yet to decide (two copies of one step running
   at once may both ask). The floor's denials (`ladder::floor_denial`: a
   `never` match, the configuration-write guard) run before that check, so
   a call added to `never` after it was held is denied, not held again, and
   the record it left is removed with a `pending_resolved` deny. Anything
   stored under the key counts as a waiting call, a record that does not
   parse included. A folder request holds too, and the call's own card replaces
   it (see the hold path). Only a record a person approved for this call (see
   there too) falls through, so a deny below still denies it; the policy is
   not asked again for it (`Asker::Approved`: the person's allow stands over
   the policy). The record is matched as the hold path matches
   it, on function, namespace and turn, not on arguments: a hook between
   bindings may rewrite them, and the harness's hook chain is trusted. A failed read denies (`gate_unavailable`) rather than ask
   the policy again. Without a policy the ladder runs again, as it always
   has. `approval::evaluate` runs the same ladder but reports a policy
   `allow` as `needs_approval` (a probe's arguments are not the call's), and
   an `always_ask` call an `approved_always` grant covers as a hold while a
   policy applies or a `rules` line for the function constrains arguments
   (`Permissions::turns_on_arguments`: neither has judged the real
   arguments), and
   `approval::resolve` checks the floor before it releases a held call: a
   function put in `never` while it waited gets the floor's denial, not
   `execute`.
4. The deployment floor, which no mode lifts: a `never` match → deny (the
   permissions envelope, the pattern as `rule_id`), in every mode, whatever
   the grants; while `never` or `always_ask` is non-empty, a call to one of
   `ladder::CONFIGURATION_WRITES` (`configuration::set` / `ensure` /
   `register` / `migrate`, any namespace) → deny `floor_protects_itself`, so
   no agent rewrites the entry that holds the floor; a sub-agent in another
   harness (`decision::is_foreign_spawn`: `harness::spawn` whose
   `arguments.harness` is anything but absent, empty or `iii`) → **hold**
   in every mode, unless the first inline rule to match it is a `deny`, or no
   inline rule matches and the policy denies it or cannot answer (deny); no
   grant, `always_allow` entry, allow rule or policy allow lifts it, since
   its agent runs with the person's own permissions there (`ladder`'s step
   2, after `never` and before `always_ask`, so an `approved_always` grant
   never covers it);
   an `always_ask` match → **hold** in every mode, unless the
   first inline rule to match the call is a `deny`, or no inline rule matches
   and the policy denies it or cannot answer (deny: the floor only makes the
   gate stricter), or an `approved_always` grant covers that exact call
   (`decision::approved_always_hit`), which continues while the `rules` list
   is valid as a whole (a probe of it still reports a hold while a policy
   applies or a `rules` line for the function constrains arguments). Such a grant is
   honoured whenever it was made, including before the function joined
   `always_ask`; only `approval::approve-always` writes one. `never` wins. Both lists compile through the rule
   compiler (`permissions::PatternList`, each pattern a deny rule, so a
   qualified pattern fails closed for a call without namespace).
   Pure short-circuits (`decision::pre_policy_allow`): `full` → continue;
   `approved_always` hit → continue (every mode); `auto` + `always_allow`
   hit → continue. `always_allow` entries match by equality fast-path or `*`
   glob (seed entries are documented as "ids / globs"); `approved_always`
   entries match by equality only, since an approval prompt stores the held
   call's id as it arrived.
5. Config rules fallback: `allow` → continue; `deny` → deny with the permissions
   envelope reason.
6. No rule matched: without `policy` configured, or with a `rules` list
   that is not valid as a whole (`WorkerConfig::rules_check`: it does not
   compile, or the parser could not read an entry: an unknown key, `action`
   or mode, `modes` that is not a list, a `rule_id` that is not a string, a
   constraint of an unknown kind or with two kinds), → **hold**. Such a list
   runs only its readable `deny` lines (`WorkerConfig::denies_only`, each
   that compiles; logged by the broken entry's place, not its content), so a
   typo never loosens a deny that works, seeds no auto-mode trust, and on
   the `always_ask` path no grant lifts it, so neither an `allow` nor a grant
   lets through what a broken `deny` was meant to stop; the policy is not
   asked about an unmatched call, though on the `always_ask` path its deny
   still stands. With one, call
   `policy.function_id` with `{ function_id, namespace?, session_id, args }`
   (args whole but for credentials, `credentials::for_policy`: credential-keyed
   values, values the called function's request schema marks `writeOnly`,
   read first with `engine::functions::info`, in the call's namespace or else
   its implicit one, in at most 500 ms and half the budget, and every value
   when it cannot be read or walked; an `allow` on values withheld that way
   holds)
   under `policy.timeout_ms` in all: `allow` → continue; `deny` → deny with the
   permissions envelope (the reply's `rule_id`, else the policy's id; its
   `reason` in the text, both one line and clipped by `policy::model_text`);
   `needs_approval` → **hold**; a reply without a valid `decision` → **hold**
   (a human look is the safe reading of "don't know"; a malformed optional
   field is dropped instead, so it never turns a deny into a hold); a
   transport failure or timeout → deny (`gate_unavailable`, the error logged,
   not shown), so a crashed policy neither waves calls through nor piles up
   holds. This is the
   spec's policy step, placed after the inline rules: they are the operator's
   explicit lines, the policy decides the rest.

Steps 4-6 live in `ladder::decide`, which `approval::evaluate` runs too
(asking the policy, never writing).

7. Hold path:
   - Idempotency backstop: an existing `function` record (any redelivered step
     without a policy; a duplicate that raced past step 3 with one) returns
     `{"decision": "hold"}` without rewriting or re-emitting. A
     `filesystem_access` record is not this call's card: the write below
     replaces it and emits. A `function` record marked approved for the same
     function id, namespace and turn instead lets the gate continue: the
     resumed call reaches a later binding of the gate, which must not hold it
     again. A record marked approved in another turn still holds.
   - `session::get` soft-fetch, detached, under what is left of the hook's
     5 s after 750 ms is kept back for the write (at most 1 s); context
     fields are omitted on any failure. With nothing left, the call is
     denied (`gate_unavailable`) and no record is written.
   - The record carries `arguments_complete` (the excerpt equals the
     arguments) and `held_by` (the caller of this `approval::gate`
     invocation, `deciders::caller_name`). The digest of the whole arguments
     (`receipts::arguments_digest`, the key of a later receipt) and the
     arguments themselves go only into the gate's copy (`Deps::held`), never
     into the record.
   - Record written **synchronously before returning hold** — write failure
     → deny (`gate_unavailable`), never hold blind. The write is a
     `state::compare-and-set` against what the backstop read: one that finds
     another value means a concurrent duplicate won the race. Its record
     stays, with the `pending_at` people answer with: skip emission.
   - `approval::on-pending-created` is called via `tokio::spawn` **after**
     the hook returns — the notification call never blocks the hook's hot
     path.

## State lifecycle and the emit gate

Two scopes, both with explicit deletion paths (approval receipts are kept in
memory, not in state: see [Approval receipts](#approval-receipts)):

| Scope/key | Created | Deleted by |
|---|---|---|
| `approval_pending/<sid>/<cid>` | in-hook, before `hold` returns | resolve · `harness::on-turn-completed` · `session::on-deleted` |
| `approval_settings/<sid>` | first user mutation (lazy; reads never write) | `session::on-deleted` · `approval::clear-settings` |

All three pending-deletion paths funnel through
`pending::delete_with_gate`, which is where exactly-once emission is decided:

1. `state::set { value: null }` — the engine swaps the value under its write
   lock and returns the prior one. **This is the atomic gate**: across any
   set of racing deleters, exactly one observes the live record.
2. `state::delete` — cleanup. The engine does **not** treat a null set as a
   delete; it stores a literal null tombstone which `state::list` would
   return forever (verified against the engine source, `builtins/kv.rs`).
   The follow-up delete removes it. A failed cleanup is benign: readers
   skip nulls (`parse_record`), and the next deletion attempt re-deletes.
3. Only a caller that got `Some(record)` back calls
   `approval::on-pending-resolved`.

Why not `state::delete` alone? The engine's delete handler is get-then-delete
(non-atomic at the worker layer) — two racing deleters could both read the
live value and double-emit.

Resolve order: read the record, compare its `pending_at` with the one the
answer names, if any (another one ends it here: `resolved: false`, nothing
written), then the approval mark (an `allow` on a `function` record only), then `harness::function::resolve`, then delete,
then emit, then the lasting folder grant of a `session` or `always` answer, only
when the harness took it. When the harness answers `resolved: false`, an answer that names its
hold returns that too, and the event's outcome is `aborted`. An `allow` the
floor refuses asks the harness to deny the call;
when the harness answers `resolved: false` (it no longer holds the call),
resolve answers `resolved: false` too, and still removes a record that
describes that hold and emits its event with outcome `aborted` (the call
ended some other way, which this decision cannot know), exactly once
(`resolve::settle_leftover`), after waiting `SETTLE_GRACE` (1 s) so the
resolve that settled the call, which says how it ended, normally cleans up
first; a settling call slower than that has its event reported as
`aborted`. The removal is one `state::compare-and-set`
from the value read to `null`, so a record written in between (a new hold
under the same key) stays, of two refused allows only one removes and
emits, and a retry after a failed delete cleans up. A record another resolve
has marked approved is left to that resolve. The `null` stays: a later
delete could remove a record written after it, and readers skip it. The approval mark is a `state::compare-and-set` that writes the
value as read with `approved: true`, so unknown fields survive; when the
key no longer holds the value read (another resolve settled it, or a new
hold replaced it), resolve writes nothing, emits nothing and answers
`resolved: false`. A mark has a single owner: an `allow` that reads a
record already marked by another resolve stops the same way, so only the
resolve that wrote the mark resumes the call, unmarks it or deletes it. A
failed `harness::function::resolve` removes the mark with a
compare-and-set against the marked value, which leaves a record settled
meanwhile as it is; a later `allow` can then own the released record. A
record left marked (a crashed owner, a failed unmark) is settled by a
`deny` or by turn/session cleanup, not by a retried `allow`. After the
resume, the stored record counts as the one resolved whether or not it
carries the mark, so a `deny` that read it unmarked still settles it.

Crash ordering in resolve: `harness::function::resolve` **first**, then
delete, then emit. A crash between resolve and delete leaks one record until
turn/session cleanup collects it; a decision is never lost. A crash before the
lasting folder grant leaves the folder open for that one call.

## Approval receipts

Receipts live in `Deps::receipts`, a `receipts::ReceiptStore` (a mutex over a
map keyed `<session_id>/<function_id>/<arguments_digest>`), never in the
state worker: a receipt lives for one harness call inside one `resolve`, and
a public state scope can be written by anything with `state::set`, which
would let a receipt be forged. Nothing about a receipt has to survive the
process; a restart drops the ones in flight, which refuses their calls.

A key holds one receipt per allow (a `Vec`), so two allowed calls with
identical arguments in one session each answer one consume.

At hold the gate also keeps its own copy of the call in `Deps::held`, a
`held::HeldCalls` keyed `<session_id>/<function_call_id>`: the intercepted
arguments, their digest and excerpt, `arguments_complete` and `held_by`.
`gate::hold` keeps one just before it writes the record, only when `held_by` is
`harness` (`held::HOLDER`), and only for the first record under a pair of ids (`Spent`
remembers the last `SPENT_LIMIT` used, a folder request's among them). It
drops copies older than `HELD_MAX_AGE_MS` (a day) and, past `HELD_LIMIT`
(10 000), the oldest; a copy past its age is not read either
(`HeldCalls::get`). A copy is forgotten once `resolve` settles the call (after
the harness answers), with the record `gate::retire_held` removes, and on the
same purges as receipts, and when the inbox shows another record under its ids
(`HeldCalls::shown`), when the record's write fails or loses a race, and when a
folder request is held under its ids. A call without a copy gets no receipt.

`functions::register` registers `approval::gate`, `approval::get-pending` and
`approval::receipt::consume` unobservable (`UNOBSERVABLE_IDS`), since their
payloads carry whole arguments, and `main` sets `III_DISABLE_TRACE_PAYLOADS=1`
before the runtime starts unless the operator set it.
`list-pending` and `get-pending` pass each record through `HeldCalls::shown`,
which takes the excerpt, `arguments_complete` and `held_by` from the
copy and sets `held_by_gate`; with `full_arguments`, which
`get-pending` allows only to a decider, it also sets `arguments` to the
copy's arguments through `redact::redact_secrets`. `held_by_gate` and
`arguments` are never stored and never deserialized.

`approval::resolve` issues one (`receipts::for_allow`, from the copy, and only
when `HeldCalls::agrees`: the stored record has the same `pending_at`, turn,
function and namespace; none for a record the gate holds no copy of) after the floor check and
before `harness::function::resolve`, only for decision `allow`, no floor
refusal and `kind: "function"`. The receipt carries the caller of
`approval::resolve` (`decided_by`) and whether an entry of `deciders` other
than `*` names it at that moment (`deciders::names`). `ReceiptStore::issue` returns an `Issued`
guard, dropped right after the harness call, success or not, and also if the
handler is dropped mid-call. Its `Drop` removes its own receipt if nobody
took it, never another allow's under the same key. The harness runs the
released function inside that call (`harness/src/deferred.rs`, the `execute` arm). Grants, mode
`full`, `allow` rules and a policy `allow` return `continue` from the gate
and issue nothing.

`ReceiptStore::consume` digests the arguments it is given and, under the
lock, takes the oldest receipt under the key whose decider is named and whose namespace matches
(`Receipt::covers_namespace`: an absent namespace on either side is the
implicit one); a receipt for another namespace stays. Otherwise it says what
it found (`Consumed`): `Used` while a receipt taken under that key for the
asked namespace is still in its release (the taken receipts are kept in the
store and each leaves with its `Issued` guard), `DeciderNotNamed` when the only
ones left here are by callers no entry names (they stay), `OtherArguments` when another
receipt for that session and function is in flight, `NoAllow` else. The purges (`on-turn-completed`,
`on-session-deleted`) call `ReceiptStore::purge`.

`arguments_digest` drops a top-level `_caller_worker_id` before
canonicalising: the engine adds it to every payload it delivers, so the
function's view of its arguments has it and the gate's (from `HookInput`)
does not. `tests/harness_integration.rs` proves the round trip through the
real harness. Key order in `canonical_json` is sorted explicitly:
`serde_json`'s map is already sorted unless a crate in the build turns on its
`preserve_order` feature, and the digest must not depend on that. The crate
turns on `serde_json`'s `float_roundtrip`, so a non-integral number reads back
as the value that was written.

## Settings: lazy seeding

`effective(stored, cfg)`: a stored record wins; otherwise the settings
are computed in memory from the live `WorkerConfig` (`default_mode` + the
`allow` rules scoped to `auto` that have no `args`; their entries carry
`granted_by: "seed"`). Of a stored record, a `seed` entry does not count
while the configuration has an `allow` with `args` that applies in auto mode
(scoped to `auto`, or with no `modes`) for exactly its pattern, or an
unreadable rule for it, and no `allow` scoped to `auto` without `args`
(`WorkerConfig::auto_allow_limited`): the rule is checked on every call
instead. `user_click` entries always count. Reads — including the gate's hot path and
`get_settings` — never write. The first mutation materializes the record
from the **current** defaults, applies the change, and writes the whole
record once (`materialize_and`); from then on the stored record wins and
later seed changes don't retroactively edit it, except that a mutation starts
from `effective`, so it drops the seeds that no longer count (one left in
would swallow a person's `add-always-allow` for the same function). Mutations use a **strict**
read (a state outage errors rather than re-seeding over an unreadable
record); the gate uses a **tolerant** read (outage degrades to defaults —
manual mode allows nothing extra, so degradation can't widen access).

Mutation helpers are immutable: `with_grant` (idempotent on exact
`function_id`) and `without_grant` return new lists.

## Configuration reload

`configuration.rs` owns the `configuration` worker integration — Path B,
mirroring `context-manager` / `session-manager`. `register_config` registers
the `WorkerConfig` JSON Schema and seeds `WorkerConfig::default()` as
`initial_value` only when no value is stored yet (re-registration preserves the
stored value); `fetch_config` reads the authoritative, env-expanded value at
boot. The register/fetch pair is **required** — a failed register/fetch aborts
boot. When nothing is stored, the built-in defaults are seeded and used.

The live value is held in a `ConfigCell` (`Arc<RwLock<Arc<WorkerConfig>>>`)
that every handler snapshots per call. `observe_config_changes` registers
the **typed** `approval::on-config-change` handler and observes
`configuration::on-updated` with it (filters on `input.id` and
`input.event_type: configuration:updated`, delivered as output). On each
update it **re-fetches** via `configuration::get` (ignoring the delivered
event) and swaps the cell, only for a stored value that validates: a failed
read, an invalid value and a `null` entry all keep the previous snapshot
(`configuration::reloaded`), since the built-in default after startup would
drop `never`, `always_ask` and `policy`. The observer of `harness::hook::on-pre-call` is
fixed at worker startup (`["*"]`, 5s, fail-closed). The config
parse is **strict** (`deny_unknown_fields`): an unparseable stored value is
rejected and the last-good snapshot kept, so a typo'd operator edit can't
silently widen access. (Per-session settings records keep their own tolerant
read — see *Settings: lazy seeding*.)

## Redaction (`redact.rs`)

Values under a credential-named key collapse to `"<redacted>"`, objects and
numbers included; a `true`, `false` or `null` stays, since it is a switch. The
names are those hidden from the policy function (`is_credential_key`), plus the
older `is_secret_key` list, which also hides `page_token` and `*_page_token`.
Strings clip at 256 **code points** (`char`, not bytes — multi-byte-heavy
strings within the cap must not be clipped) with `…`; recursion is capped at
depth 64 → `"<max-depth>"` sentinel; the walk never mutates its input. Applied
once, at record-build time — `resolve` passes the stored excerpt through
without re-redacting.

## Engine facts this code depends on

Verified against the engine source (`~/workspaces/personal/motia/iii`):

- `state::set` returns `{ old_value, new_value }` atomically; a null value
  is **stored**, not a delete (hence the two-step delete above).
- `state::get` / `state::delete` return the (old) value or null;
  `state::list` returns the scope's **values only**, no keys, no pagination.
- `observe` returns a handle at once: an observer is `pending` until the
  observed function's worker registers it and accepts the observer, then
  `active`. Boot therefore never depends on a sibling being up; the hook
  observers log when they become active and when the harness refuses one.

## Testing

- **Unit** (`cargo test`): every module has a suite beside it. Pure-logic
  modules (`decision`, `redact`, `denial`, `settings`, `permissions`, `types`, …) run with
  no engine. The `approval::*` handlers run against a real spawned engine via
  `testkit::engine` (`III_ENGINE_BIN` or `iii` on PATH, plus the standalone
  `state` worker at `III_STATE_BIN`; self-skips otherwise), so
  `delete_with_gate`'s null-tombstone invariant is exercised against the
  genuine kv contract. The gate suite reproduces the seven
  prior-art permission-matrix cases plus the fail-closed rows.
- **Integration** (`cargo test --test integration`): spawns a real engine
  (`III_ENGINE_BIN` or `iii` on PATH) and the standalone `state` worker
  (`III_STATE_BIN`; self-skips without either) with `configuration` +
  `state` real and the unbuilt siblings faked
  in-process. Verifies the no-tombstone invariant, exactly-once event
  delivery to observers through the engine, and reactive configuration
  reload.
