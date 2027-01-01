# approval-gate

> **Status (2026-10-29):** a design record written for iii 0.25 and earlier,
> when an event was a trigger type that consumers bound with `registerTrigger`
> and functions were invoked with `trigger`. iii 0.26 removes triggers: an
> event is a private function its worker calls when the event happens, a
> consumer observes it with `iii.observe`, and functions are invoked with
> `iii.call`. The function each trigger type became is listed in
> [`2026-10-observe-v2/functions.md`](../2026-10-observe-v2/functions.md).
> This document is kept as written.

Worker prefix: `approval::*`

## Definition

`approval-gate` is the **policy and decision surface for human-held function calls**: which calls
need a human, how the human answers, and how the decision reaches the parked turn. It is an
optional sibling of the [harness](harness.md) — the harness ships the mechanics (a `pre_trigger`
[hook](harness.md#hooks) that can *hold* a call, and
[`harness::function::resolve`](harness.md#harnessfunctionresolve) to deliver or release it); this
worker ships the policy, the decision RPCs, the pending inbox, and the notification triggers. The
harness never embeds approval logic (see
[harness.md § Out of scope](harness.md#out-of-scope-future-sibling-workers)).

Three surfaces, one worker:

1. **The gate** — `approval::gate`, a `pre_trigger` hook the worker binds itself at startup as
   an iii trigger on the harness's `harness::hook::pre_trigger` trigger type. It evaluates
   per-session mode, allow-lists, and the yaml policy, and answers `continue`, `deny`, or `hold`.
2. **The decision plane** — `approval::resolve` plus the per-session settings RPCs
   (`set_mode`, `add_always_allow`, `approve_always`, …). Only for a caller `deciders` names.
3. **The pending inbox** — a denormalized, **ephemeral** index of held calls
   (`approval::list-pending` / `approval::get-pending`) plus two trigger types
   (`approval::pending-created` / `approval::pending-resolved`) that notification workers and UIs
   bind to.

The inbox is deliberately ephemeral: a record exists only while a call is held. Every record has an
explicit deletion path and a sweep as GC backstop (see [State lifecycle](#state-lifecycle)) — the
worker keeps **no resolved-approval history**. The transcript's `function_result` and the
`pending_resolved` event are the audit trail; a deployment that wants history binds the trigger and
keeps its own log.

## Role in the stack

The gate sits *outside* the loop. It is called synchronously at one hook point, and it talks back
to the harness through exactly one function (`harness::function::resolve`). It never mutates the
turn record, never appends to the session, and never executes the held function itself — on
approval, the **harness** runs the released call through its own trigger pipeline
(`action: "execute"`; see [Decision flow](#decision-flow-approvalresolve)).

```mermaid
sequenceDiagram
  participant H as harness
  participant AG as approval-gate
  participant CFG as configuration
  participant UI as console / inbox UI
  participant N as notification worker

  Note over H,AG: startup: registerTrigger harness::hook::pre_trigger → approval::gate
  Note over AG,CFG: startup: configuration::register id "approval-gate"<br/>bind configuration trigger
  H->>AG: pre_trigger hook approval::gate
  alt policy allows
    AG-->>H: decision continue
  else policy denies
    AG-->>H: decision deny + reason
  else needs human
    AG->>AG: write approval_pending record (sync, in-hook)
    AG-->>H: decision hold + pending_timeout_ms
    Note over H: call checkpoints pending, held_by approval::gate;<br/>turn parks
    AG--)N: approval::pending-created (async)
    UI->>AG: approval::resolve {decision}
    alt allow
      AG->>H: harness::function::resolve {action: "execute"}
      Note over H: re-enqueue turn; run released call through<br/>remaining trigger pipeline
    else deny
      AG->>H: harness::function::resolve {action: "deliver", is_error}
    end
    AG->>AG: delete approval_pending record
    AG--)N: approval::pending-resolved (async)
  end
  UI->>CFG: configuration::set "approval-gate" entry
  CFG--)AG: configuration:updated trigger
  Note over AG: reload default_mode / always_allow_seed /<br/>pending_timeout_ms in memory
```

## Permission model

Approval behaviour is governed per session by a **permission mode** plus two allow-lists. The
semantics are ported unchanged from the proven implementation
(`harness/src/turn-orchestrator/hook.ts` `consultBefore`, exercised by
`mode-approval.e2e.test.ts`); only the wire mechanics differ.

- **`manual`** (default) — everything prompts except `allow` rules, the policy function's
  `allow` answers, and `approved_always` grants. The safe default.
- **`auto`** — like manual, plus the session's curated `always_allow` list short-circuits to allow.
- **`full`** — everything is allowed except what the deployment's floor keeps: `never` still
  denies and `always_ask` still holds (see [Evaluation order](#evaluation-order)). UIs should render
  a persistent banner while active.

Under every mode sits the deployment's **floor**, two optional lists of function patterns in the
[configuration](#configuration): **`never`** (denied in every mode; no grant lifts it) and
**`always_ask`** (held in every mode; only an `approved_always` grant for that exact function lets a
call through, and a call whose first matching inline rule is a `deny`, or that no inline rule
matches and the policy denies or cannot answer for, stays denied). No mode, `always_allow` entry,
`allow` rule or policy answer lifts either. While either list is non-empty, the floor also protects
itself: the configuration writes (`configuration::set`, `ensure`, `register`, `migrate`) are denied
in every mode, so no agent rewrites the entry that holds it through them. Anything else that can
change the stored entry (its files under the `fs` adapter, through a shell) is the deployment's to
keep away from agents, or in `never`.

Two allow-lists with deliberately different semantics:

- **`approved_always`** — per-session grants made from an approval prompt ("approve always"
  button). They are *remembered human decisions*, not an auto-policy, so they hold in **every
  mode** — including manual.
- **`always_allow`** — a curated trust profile (seeded from the deployment's
  [`always_allow_seed`](#configuration)), consulted **only in auto mode**. Dormant under manual:
  the user can build it up, but it only takes effect when they opt into auto.

### Evaluation order

`approval::gate` evaluates each call against a single settings snapshot (race-safe — one read per
call):

```mermaid
flowchart TD
  start["approval::gate (pre_trigger)"] --> humanOnly{"target is approval::*?"}
  humanOnly -->|yes| deny1["deny (human_only_function)"]
  humanOnly -->|no| snapshot["effective settings = stored record ?? configuration defaults"]
  snapshot --> never{"matches never?"}
  never -->|yes| deny4["deny (never)"]
  never -->|no| guard{"floor set AND configuration write?"}
  guard -->|yes| deny5["deny (floor_protects_itself)"]
  guard -->|no| ask{"matches always_ask?"}
  ask -->|yes| askRule{"first matching inline rule is a deny?"}
  askRule -->|yes| deny2
  askRule -->|no| askPolicy{"policy configured, no inline rule matched, and the policy denies or cannot answer?"}
  askPolicy -->|yes| denyP["deny (policy / gate_unavailable)"]
  askPolicy -->|no| askGrant{"function_id in approved_always, and the rules valid as a whole?"}
  askGrant -->|yes| allow
  askGrant -->|no| hold
  ask -->|no| full{"mode full?"}
  full -->|yes| allow[continue]
  full -->|no| approvedAlways{"function_id in approved_always?"}
  approvedAlways -->|yes| allow
  approvedAlways -->|no| autoAllow{"mode auto AND function_id in always_allow?"}
  autoAllow -->|yes| allow
  autoAllow -->|no| valid{"rules valid as a whole?"}
  valid -->|yes| rules{"configuration rules, first match"}
  valid -->|no| denyLines{"its readable deny lines, first match"}
  denyLines -->|deny| deny2
  denyLines -->|no match| hold
  rules -->|allow| allow
  rules -->|deny| deny2["deny (permissions envelope reason)"]
  rules -->|no match| hasPolicy{"policy configured?"}
  hasPolicy -->|no| hold["write pending record, hold (no hook time left: deny)"]
  hasPolicy -->|yes| yaml["policy function (policy.timeout_ms, default 2s)"]
  yaml -->|"allow, values seen"| allow
  yaml -->|"allow, every value withheld"| hold
  yaml -->|deny| deny2
  yaml -->|"needs_approval / no valid decision"| hold
  yaml -->|"error / timeout"| deny3["deny (gate_unavailable)"]
```

With a policy configured, a call that already has a pending record (a redelivered step) holds
again without walking the ladder, so a redelivered step does not ask the policy function a second
time; two copies of the same step running at once may both ask it. The floor's denials (`never`,
the configuration-write guard) run before that check, so a call added to `never` after it was held
is denied, not held again; they run again at `approval::resolve`, so a person's allow of such a
call delivers the floor's denial instead of running it. A stored value that does not parse as a
record holds the call too, without asking the policy; a read that fails denies the call
(`gate_unavailable`) rather than ask the policy again. Without a policy the ladder runs
again, as it always has. The configuration
`rules` are the operator's explicit lines and win; the policy function decides only what no rule
matched (see [Yaml policy dependency](#yaml-policy-dependency)). The floor comes before both, and
before the mode: `never` wins over `always_ask`, and an `approved_always` grant lifts `always_ask`
whenever it was made, a grant from before the function joined `always_ask` included. Grants are
written only by `approval::approve-always` (human-only for agents; a console calls it when a person
picks "approve always"), or by whatever can write the `approval_settings` state scope.

### Mode matrix

| Mode | `never` | `always_ask` | `always_ask` + `approved_always` | `rules` `allow` | `approved_always` | `always_allow` | `rules` `deny` | otherwise (`policy`, else hold) |
|---|---|---|---|---|---|---|---|---|
| `manual` | deny | hold | allow | allow | allow | dormant | deny | policy / hold |
| `auto` | deny | hold | allow | allow | allow | allow | deny | policy / hold |
| `full` | deny | hold | allow | allow | allow | allow | allow | allow |

A call `always_ask` covers whose first matching `rules` entry is a `deny` is denied in every mode
(a `deny` an earlier `allow` shadows does not count); so is one no `rules` entry matches that the
`policy` denies or cannot answer for, before any grant. While `never` or
`always_ask` is non-empty, a configuration write is denied in every mode.

A sub-agent in another harness (`harness::spawn` naming a `harness` other than `iii`,
chat-harnesses H32) is part of the floor too, after `never` and before `always_ask`: held in every
mode, and no grant (`approved_always`, `always_allow`, an `always_ask` grant), allow rule or policy
`allow` lifts it, since its agent runs with the person's own permissions in that harness. Only a
deny makes it stricter: `never`, the first matching `rules` entry being a `deny`, or, when no entry
matches, the `policy`'s deny or failure. The harness starts one only on the release of this hold.

Fail-closed reaffirmation (see [README § Security model](README.md#security-model)): manual mode
never auto-allows anything except `allow` rules, the policy function's `allow` answers and explicit
`approved_always` grants. A policy outage degrades to **deny**, never to allow or to an unattended
hold.

## The `approval::gate` hook

One function, bound to the harness's `pre_trigger` point as an iii trigger. The worker registers
the binding itself at startup — installing the gate is installing the hook (see
[harness.md § Hooks › Registration](harness.md#registration)):

```typescript
iii.registerFunction("approval::gate", gate);
iii.registerTrigger({
  type: "harness::hook::pre_trigger",
  function_id: "approval::gate",
  config: {
    functions: ["shell::*", "harness::spawn"],
    timeout_ms: 5000,
    on_error: "fail_closed",
  },
});
```

`on_error: "fail_closed"` is already the `pre_*` default — a crashed gate must deny, not wave calls
through. The `functions` globs narrow which dispatches consult the gate; omit them to consult on
every call.

**Ordering caveat.** `pre_trigger` hooks run **after** the harness's fail-closed allow/deny globs —
a hook narrows the policy, never widens it (see
[harness.md § Hook points](harness.md#hook-points)). A call that matches no `allow` glob is denied
before the gate ever sees it. A deployment that wants *everything* gated by approvals therefore
sets a broad dispatch policy (`functions.allow: ["*"]`) and lets the gate hold/deny per this spec's
permission model.

Contract (maps `HookInput` → `HookOutput`, both defined in
[harness.md § Hooks › Contract](harness.md#contract)):

- **`{ decision: "continue" }`** — the permission model allows the call (mode / allow-lists / yaml
  `allow`).
- **`{ decision: "deny", reason }`** — yaml `deny` (the [`DenialEnvelope`](#denialenvelope)'s
  human-readable `reason`), human-only defense, or fail-closed transport failure
  (`gate_unavailable`). The harness answers the call with an `is_error` function_result carrying
  the reason — the model sees it and can adapt.
- **`{ decision: "hold", pending_timeout_ms }`** — yaml `needs_approval` (or any "no rule matched"
  fallback). Before returning `hold`, the gate **synchronously writes** the
  [`PendingApprovalRecord`](#pendingapprovalrecord) — a held call must never be invisible to the
  inbox. If that state write fails, the gate returns `deny` (`gate_unavailable`) instead: fail
  closed, never hold blind. `approval::pending-created` emits asynchronously *after* the record is
  written — notification fan-out never blocks the hot path.

The hook runs inside the harness's at-least-once steps and MUST be idempotent: a redelivered step
re-runs the gate for the same `function_call_id`. The pending record is keyed on
`{ session_id, function_call_id }`. With a policy configured, the gate looks it up before walking
the ladder: a call that already has one holds again without re-evaluating, so a redelivered step
does not ask the policy function a second time and a second, different answer cannot release a call
a person has yet to decide. Two copies of the same step running at once may both ask it. Without a
policy, a redelivered step walks the ladder again. Either way a duplicate hold is a no-op on the
existing record (and emits no second `pending_created`).

Everything the record needs is on `HookInput` (`session_id`, `turn_id`, `depth`, `metadata`,
`call`); session context (`title`, `description`, `metadata`) is soft-fetched via
`session::get` at hold time — best-effort, fields are omitted on failure, and the fetch must
respect the hook's `timeout_ms` budget.

The record also carries `arguments_complete` (whether `arguments_excerpt` shows the arguments
whole) and `held_by` (on this record: the caller of the `approval::gate` invocation that held it, as
the engine named it, `harness` for a harness turn; the harness's own checkpoint field `held_by`
names the hook function instead).

## Decision flow (`approval::resolve`)

The human decision arrives at `approval::resolve { session_id, function_call_id, decision, reason? }`
(only a caller `deciders` names). The gate looks up the pending record (it carries the `turn_id`
the harness needs), then:

- **`decision: "allow"`** → `harness::function::resolve` with **`action: "execute"`** — the harness
  marks the held call *released*, re-enqueues the turn, and the loop runs it through the
  **remaining trigger pipeline**: the `pre_trigger` chain resumes after the holding hook, the
  target is invoked with the original call's provenance, `post_trigger` hooks run over the result,
  and the checkpoint flips `pending → dispatched → done` with the existing at-most-once redelivery
  protection (see [harness.md § `harness::function::resolve`](harness.md#harnessfunctionresolve)).
  The gate never invokes the target itself — doing so would bypass `post_trigger` redaction, the
  per-call checkpoints, and provenance propagation.
- **`decision: "deny"`** → `harness::function::resolve` with `action: "deliver"`,
  `is_error: true`, content rendering a [`DenialEnvelope`](#denialenvelope)
  (`denied_by: "user"`, the operator's `reason`, redacted `args_excerpt`), and the envelope as
  `details`.

Then, in order: delete the pending record (the [emit-once gate](#deletion-is-the-emit-gate)), and
emit `approval::pending-resolved` with `outcome: "allow" | "deny"`.

**No decision record is persisted — by design.** The prior implementation wrote every decision to a
state row (`approvals/<session_id>/<function_call_id>` via `harness/src/approval-gate/resolve.ts`)
that nothing ever deleted — one permanent row per resolved call, forever (the e2e suite even
asserts the row survives the turn). Greenfield removes the scope entirely: the decision flows
straight into `harness::function::resolve`, the turn record and transcript carry the durable
outcome, and the only approval-gate state row (the pending record) dies with the resolution.

**Idempotency.** Duplicate resolves are safe end to end: `harness::function::resolve` is
idempotent on the deterministic entry id (`e_<turn_id>_<function_call_id>`), and only the resolve
that actually deletes the pending record emits `pending_resolved`. A resolve for an unknown
`{ session_id, function_call_id }` returns `{ resolved: false }` and emits nothing. Crash ordering:
the gate calls `harness::function::resolve` *first*, then deletes, then emits — a crash between the
two leaks one record until the [sweep](#sweep-the-gc-backstop) collects it; it can never lose a
decision.

## Approval receipts

A call released by `approval::resolve` reaches its function exactly as one an `allow` rule, a
grant or mode `full` let through, and the pending record is gone by the time anyone could look. A
receipt tells the function that a connection `deciders` names allowed exactly these arguments, once.
Seeing the call in `approval::list-pending` does not: the record exists while the person is still
deciding.

A receipt is evidence of a named connection, not of a person: a connection chooses its own name, and
the engine does not authenticate it. It must not be the only guard before an action that cannot be
undone, such as a payment or a message sent as someone.

- **Issued** by `approval::resolve`, and only there: for a `kind: "function"` record, decision
  `allow`, that the floor does not refuse, just before `harness::function::resolve`
  (`action: "execute"`). The harness runs the function during that call. Key
  `<session_id>/<function_id>/<digest>`, the digest from the gate's own copy of the call (below);
  a call the gate holds no copy of gets no receipt. Value
  `{ function_call_id, decided_at, decided_by, namespace?, … }`, `decided_by` the caller of
  `approval::resolve` as the engine stamped it.
- **Counts** only when an entry of `deciders` other than `*` names `decided_by`. Under `*` anyone may
  decide, an agent's own connection included, so the allow releases the call but `consume` answers
  `decider_not_named` and takes nothing.
- **Held in the gate's memory, not in `state`.** A receipt lives for one harness call inside one
  `resolve`, so nothing about it must outlive the process; a state scope is writable by anything
  that can call `state::set`, agents with `state::*` included, so a receipt there could be forged.
  A gate that stops loses its receipts, which refuses the calls in flight, never lets one through.
- **Not issued** for a `deny`, a floor refusal, a grant (`approved_always`), mode `full`, an
  `allow` rule, a policy `allow` or a call left to the session's own limits
  (`approval::let-through`). "Approve always" from a prompt releases the held call through
  `approval::resolve`, so that one call gets a receipt; later calls the grant lets through get
  none.
- **Withdrawn** when the harness call ends, whether it worked or not (a guard dropped after the
  call). It withdraws its own receipt only: a concurrent allow of identical arguments keeps its
  own beside it under the same key. What the function did not take during its
  run it never will.
- **Purged** where pending records are: `harness::turn-completed` (by `turn_id`) and
  `session::deleted` (by `session_id`).
- **Consumed** by [`approval::receipt::consume`](#approvalreceiptconsume): the gate digests
  the arguments it is given, then under one lock finds the receipt, checks its namespace and removes it. Of
  any number of racing consumes exactly one answers `approved: true`; a second consume answers
  `false`.

**The digest.** `"sha256:" + hex(sha256(canonical))`, where `canonical` is the arguments as JSON
with object keys sorted by their UTF-8 bytes, no whitespace, a number that is integral and within
±2^53 written as an integer (`1.0` as `1`, `-0.0` as `0`), and every other number, string and
literal as `serde_json` writes it. A top-level `_caller_worker_id` is left out first: the engine
adds it to every payload it delivers, so the function sees it and the gate does not.
`{"b":1,"a":[1.0,2]}` and `{"a":[1,2],"b":1.0}` have one digest. It is taken before redaction and
is not salted, so a short secret among otherwise visible arguments could be guessed from it
offline: it is kept only in the gate's memory, never on the record, in the inbox or on an event.

**When the arguments differ.** `consume` answers `false` when the function's arguments are not
the ones the gate held: a hook later in the `pre_call` chain changed them, or the harness stamped
them at release (it re-stamps `fs_scope` on `shell::*` / `coder::*` calls from the session's
grants as they are then). A later hook that holds the released call again releases it after the
receipt was withdrawn, so that call is refused too.

**Using it.** A function that wants every call held and allowed by a named connection puts
itself in the floor's `always_ask` (so every call is held, in every mode), has the connections people
allow from named in `deciders` (an allow by a caller only `*` admits is no proof) and, at the top of its
handler, calls `approval::receipt::consume` with its session (the harness stamps
`__harness_session` on the call's metadata), its own id, the arguments it received and its
namespace; it refuses unless `approved` is `true`. An `approved_always` grant lifts `always_ask`,
and calls it lets through carry no receipt, so the function refuses them too. Each allow issues
its own receipt, so two allowed calls with identical arguments in one session are never answered
`true` more than twice; when their releases overlap, one may take the other's receipt, also when a named
decider allowed only one of them, and the other be refused. The receipt is withdrawn when the release call returns or the gate stops waiting for it (an
hour): consume before doing anything.

**What it rests on.** At hold the gate keeps its own copy of the call in memory: the arguments it
intercepted, whole, their digest and excerpt, `arguments_complete` and `held_by`. Only a call the
harness's hook holds gets one, and only the first record under a session and call id: a later hold
under them issues no receipt. A receipt is issued only from that copy, and only while the pending record is still that
hold's, with the same turn, function and namespace. The inbox shows the excerpt, `arguments_complete` and
`held_by` from the copy and marks the record `held_by_gate`; `approval::get-pending` with
`full_arguments: true` returns the copy's arguments whole (credential-named values hidden) to a
caller in `deciders`. A gate that restarted has no copy, and copies are dropped a day after the hold
or, past 10 000, oldest first: such a call is released without a receipt. The harness runs the
arguments in its turn record, in public state, so a worker that rewrites them there makes `consume`
refuse, never pass. Whose allow counts is up to the entries of `deciders` (see
[Who decides](#who-decides)); keep agents away from those connections and from `state::*` writes, as
`always_ask` already requires. Receipts and copies live in one gate process: run one gate per engine.

### Who decides

The engine stamps every call with the name of the connection that made it
(`caller.worker_name`). On iii 0.27.1 a call an agent makes through the harness arrives as `harness`,
one through `mcp-server` as `mcp-server`, an observer's delivery as `iii-engine`, `iii call` as
`iii-cli:call` (`<hostname>:<pid>` when the CLI's telemetry is off), and a page the console hosts as
`browser:` and eight hex characters that change with every connection. `approval::resolve`,
`approval::approve-always`, `approval::let-through`, `approval::set-mode`, `approval::add-always-allow`,
`approval::remove-always-allow` and `approval::clear-settings` accept only a caller the
configuration's `deciders` names, and refuse anyone else with `approval/not_a_decider` before they
change anything; so does `approval::get-pending` with `full_arguments: true`. The default is `["*"]`,
every caller but `harness`, `mcp-server`, `iii-engine` and names starting with `rbac-proxy:` (a worker
behind that proxy, unless its auth function granted it its own name), which never decide: a list naming
one is refused. A harness or MCP server under another name, such as `mcp-server-team` from compose, is
not recognized: it decides under `*`, and only a list without `*` keeps it out. `["iii-cli:call"]` takes decisions only from `iii call`. An entry ending in `:` is a prefix;
`browser:` lets the console decide, and with it every page the console hosts, and the gate logs a
warning while one is set. A call that arrives without a caller name is refused.

A name is a connection, not a person, and a connection chooses its own: an agent that runs `iii call` itself arrives as a person at a
terminal does, and no list tells them apart. Name only connections agents cannot use.

## State lifecycle

The sustainability contract. The state worker's interface is `{ scope, key, value }` — **no TTL,
no expiry** is part of that contract, so correctness MUST NOT rely on backend expiry (whether the
deployment backs `state` with Redis, the file adapter, or anything else). Instead:

> **Every record this worker writes has an explicit deletion path, and a periodic sweep is the GC
> backstop for any path a crash interrupts.**

One exception: a floor-refused `allow` that the harness had already settled clears a leftover
`approval_pending` record to `null` with a compare-and-set and leaves that `null` in place, since a
later delete could remove a hold written after it. Readers skip it and no purge reaches it
(`state::list` returns no keys); it happens once per such refusal.

```mermaid
flowchart TD
  hook["approval::gate decides hold"] --> write["write approval_pending record (sync, in-hook)"]
  write --> emit["emit pending_created (async)"]
  emit --> live["record live in inbox"]
  live -->|"approval::resolve allow / deny"| del1["function::resolve, then delete record"]
  live -->|"harness::turn-completed (turn went terminal)"| del2["purge turn's records"]
  live -->|"session::deleted"| del3["purge session's records + settings"]
  live -->|"sweep: now past expires_at"| del4["function::resolve is_error timeout, delete record"]
  del1 --> emitR["emit pending_resolved (once, gated on delete)"]
  del2 --> emitR
  del3 --> emitR
  del4 --> emitR
```

### `approval_pending/<session_id>/<function_call_id>` — the inbox record

- **Created**: synchronously inside `approval::gate`, *before* the hook returns `hold`. Write
  failure → fail-closed `deny`. There is never a held call without an inbox record.
- **Deleted** (any one of):
  1. **`approval::resolve`** — the primary path, immediately after `harness::function::resolve`
     succeeds.
  2. **`harness::turn-completed`** — the record's turn went terminal
     (`cancelled` / `failed`, e.g. `harness::stop` cascaded an abort). Purge every record carrying
     that `turn_id`; emit `pending_resolved` with `outcome: "aborted"`. (A `completed` turn has no
     live holds by construction; the purge is a harmless stale-record cleanup if any survived a
     crash.)
  3. **`session::deleted`** — purge every pending record for the session (plus the settings record,
     below); emit `pending_resolved` with `outcome: "aborted"` per record.
  4. **The sweep** — see below.

### Sweep (the GC backstop)

A cron-bound handler (`approval::sweep`, every ~60s) lists the `approval_pending` scope and, for
each record with `expires_at <= now`:

1. `harness::function::resolve` (`action: "deliver"`, `is_error: true`, timeout denial) — a no-op
   `{ resolved: false }` when the harness's own pending sweep or another path already resolved the
   call.
2. Delete the record.
3. Emit `approval::pending-resolved` with `outcome: "timeout"` (gated on the delete, below).

`expires_at = pending_at + pending_timeout_ms` — the same value the hook returned on `hold`, so the
gate's sweep and the harness's pending sweep fire on the same deadline and coexist idempotently
(deterministic entry ids make double-resolution a no-op; the harness sweep also remains the
backstop for holds whose gate worker died). The sweep also collects records orphaned by a crash
between resolve and delete — which is why no delete path needs to be transactional.

### `approval_settings/<session_id>` — per-session settings

- **Created lazily, on first mutation only.** Reads never write: the *effective* settings are the
  stored record when one exists, else the configuration defaults (`default_mode`,
  `always_allow_seed`) computed in memory. A session that never customizes its approvals writes
  **zero** state rows. On the first mutation (`set_mode`, `add_always_allow`, `approve_always`, …)
  the record is initialized from the current defaults — seed entries carry
  `granted_by: "seed"` — and the mutation is applied; from then on the stored record wins (a later
  seed change does not retroactively edit it, except that a `seed` entry does not count while the
  rules have an `allow` with `args` that applies in auto mode for exactly its pattern, or an
  unreadable rule for it, and none scoped to `auto` without `args`).
- **Deleted** on `session::deleted` (the trigger binding replaces the prior deployment's unwired
  console-side cleanup), or explicitly via `approval::clear-settings`.

### Deletion is the emit gate

All four deletion paths delete through one helper: `state::set` with `value: null`, checking the
returned `old_value`. Only the caller that observed a non-null `old_value` emits
`pending_resolved` — concurrent paths (a resolve racing the sweep racing a turn abort) produce
exactly one event per record. This also keeps `pending_resolved` honest as a badge-clearing signal
for UIs.

### Why this matters operationally

Aggressive deletion is not just hygiene — it is what keeps the worker cheap. `state::list` returns
a whole scope, values-only, with no pagination or prefix queries; `approval::list-pending` is a
full-scope scan filtered in the worker. That stays O(live holds) — typically a handful — precisely
*because* fulfilled approvals are deleted the moment they resolve. Records are fully
self-describing (ids live inside the value) so the scan needs no key material.

| Record | Created | Deleted by | Backstop |
|---|---|---|---|
| `approval_pending/<sid>/<cid>` | in-hook, before `hold` returns | resolve · turn terminal · session deleted | sweep on `expires_at` |
| `approval_settings/<sid>` | first user mutation (lazy; reads never write) | `session::deleted` · `approval::clear-settings` | none needed — ≤1 row per session, dies with the session |
| receipts (gate memory, `<sid>/<function_id>/<digest>`) | `approval::resolve` allow, before the release | the release returning · `approval::receipt::consume` · turn terminal · session deleted | process exit — lives one harness call |
| decision records | — none in greenfield — | — | — |

## Configuration

`always_allow_seed` and `pending_timeout_ms`, named elsewhere in this document, are not fields of
the shipped worker: its auto-mode trust list comes from the `rules` scoped to `auto` that have no
`args`, and a pending approval does not time out (turn and session cleanup remove it). The fields
are the ones below.

The worker owns one entry — id **`approval-gate`** — in the engine's built-in `configuration`
worker, following the same pattern as [llm-router § Configuration](llm-router.md#configuration). At
startup it calls `configuration::register` with the id, a JSON Schema, and an `initial_value`.
Operators edit this entry in the console's Configuration screen: the registered schema validates
values, while the approval-gate's explicit injected configuration UI renders the controls.
Deployment approval defaults live here and nowhere else; the hook binding is a trigger registration,
not configuration (see [The `approval::gate` hook](#the-approvalgate-hook)).

```jsonc
// configuration entry "approval-gate"
{
  "default_mode": "manual",            // manual | auto | full — sessions with no stored settings
  "rules": [                           // inline rules, first match wins; no match → policy, else hold
    "!approval::*",
    { "function": "state::get", "action": "allow", "modes": ["auto"] }  // seeds auto-mode trust
  ],
  "grant_reask_limit": 3,              // re-asks per held call for filesystem access (default 3)
  "policy": {                          // optional; absent or null → a call no rule matched holds
    "function_id": "policy::check_permissions",
    "timeout_ms": 2000                 // default 2000, below 4000
  },
  "never": ["secrets::*"],             // denied in every mode; no grant lifts it (default [])
  "always_ask": ["shell::*"],          // held in every mode unless approved_always (default [])
  "deciders": ["*"]                    // who may decide (default); see Who decides
}
```

| Field | Type | Purpose |
|---|---|---|
| `default_mode` | `"manual" \| "auto" \| "full"` | Effective mode for sessions with no stored `approval_settings` record. Default `"manual"`. |
| `rules` | `(string \| object)[]` | Inline permission rules, first match wins: a bare id or glob allows, `!` denies; objects add `modes` and argument constraints. An allow rule scoped to `"modes": ["auto"]` and without `args` seeds the auto-mode `always_allow` list of a session with no stored record; one with `args` is checked on every call. A call no rule matched goes to `policy`, else holds. Default `["!approval::*"]`. |
| `grant_reask_limit` | `integer` | How many times `approval::filesystem-access-watch` holds the same call again for a filesystem-access rejection before it lets the error reach the model. Default `3`. |
| `policy` | `{ function_id, timeout_ms? } \| null` | Optional policy function asked about a call no rule matched (see [Yaml policy dependency](#yaml-policy-dependency)). `function_id` must not be an `approval::*` function; `timeout_ms` defaults to `2000` and must be at least 1 and below `4000`. Absent or `null`: a call no rule matched holds. |
| `never` | `string[]` (function patterns) | The floor: denied in every mode, whatever the grants, rules or policy. Patterns use the `rules` grammar without `!` and without whitespace (globs, the `<namespace>/` qualifier). Default `[]`. |
| `always_ask` | `string[]` (function patterns) | The floor: held in every mode; only an `approved_always` grant for the exact function lets a call through, and a call whose first matching inline rule is a `deny`, or that no inline rule matches and the `policy` denies or cannot answer for, is still denied. Same grammar as `never`. Default `[]`. |
| `deciders` | `string[]` (caller names) | Who may decide: the callers, by the engine-stamped `caller.worker_name`, that the decision functions accept (see [Who decides](#who-decides)). An entry ending in `:` is a prefix. `harness`, `mcp-server`, `iii-engine` and names starting with `rbac-proxy:` are refused. `*` admits every other caller. Default `["*"]`. |

A `never` or `always_ask` list with an invalid pattern is refused as a whole (the schema refuses the
common mistakes, the worker the rest): dropping it the way a bad `rules` list is dropped would lift
the floor, so the worker does not boot with it as its stored value (a `--config` seed with one fails to
load, which stops a first boot), and a hot
reload keeps the last good configuration. While either list is non-empty, agents cannot write
configuration in any mode, so the floor is changed by a person with `configuration::set`; the
console's form for this entry does not yet have fields for `never`, `always_ask` or `policy`.

Reactive reload — no polling:

```typescript
iii.registerFunction("approval::on-config-change", async () => reloadDefaults());
iii.registerTrigger({
  type: "configuration",
  function_id: "approval::on-config-change",
  config: {
    configuration_id: "approval-gate",
    event_types: ["configuration:registered", "configuration:updated"],
  },
});
```

Required boot dependency: the gate registers its entry with the `configuration` worker and reads
it at boot, and a failed register or read stops the boot. With nothing stored yet, the `--config`
seed is stored and used, or the built-in defaults when there is none — fail-safe, never
fail-open. Per the configuration worker's boundaries: the entry holds **deployment**
defaults only (schema-validated, operator-editable); per-session data lives in `state`, and
`configuration::set` replaces the whole value — clients read-merge-write to edit one field.

## Functions

The gate (called by the harness only, via the `harness::hook::pre_trigger` trigger binding):

- `approval::gate` — the `pre_trigger` hook: evaluate the permission model, answer
  `continue` / `deny` / `hold`; writes the pending record on hold.

Decision plane (only a caller `deciders` names, `approval::get-settings` aside; see
[Who decides](#who-decides) and [Agent exposure](#agent-exposure)):

- `approval::resolve` — apply a human decision to a held call: release it for execution (`allow`)
  or deliver a denial (`deny`); deletes the pending record and emits `pending_resolved`.
- `approval::set-mode` — set the session's permission mode (`manual` / `auto` / `full`).
- `approval::add-always-allow` / `approval::remove-always-allow` — curate the session's auto-mode
  trust list (idempotent add / remove).
- `approval::approve-always` — record a per-session "approve always" grant (honoured in every mode).
- `approval::let-through` — say that the session's own limits do the asking: a call nothing else decided
  on is not held while the harness says the session has limits.
- `approval::get-settings` — read the session's *effective* settings (stored record or
  configuration defaults); never writes.
- `approval::clear-settings` — drop the session's stored settings record.
- `approval::receipt::consume` — called by a released function, not a console: take the
  single-use receipt an allow left for exactly this call (see
  [Approval receipts](#approval-receipts)).

Inbox reads (operator/console):

- `approval::list-pending` — the pending inbox across sessions, with tenancy filters; the catch-up
  path for notification workers after a restart.
- `approval::get-pending` — read one pending record; `null` when resolved or unknown.

Internal (trigger handlers; not called directly):

- `approval::on-config-change` — configuration trigger handler (reload deployment defaults).
- `approval::on-session-deleted` — `session::deleted` handler (purge settings + pending records).
- `approval::on-turn-completed` — `harness::turn-completed` handler (purge the turn's pending
  records).
- `approval::sweep` — cron handler (expire pending records past `expires_at`).

`approval::gate`, `approval::get-pending` and `approval::receipt::consume` are registered
unobservable, since their payloads carry a held call's whole arguments, and the gate turns off the
SDK's trace payloads unless the operator set `III_DISABLE_TRACE_PAYLOADS`.

## Triggers

### Trigger types emitted

Two custom trigger types, registered by this worker and bound by consumers with the standard
two-step pattern (see [README § Reactive pattern](README.md#reactive-pattern)). Both configs accept
`{ session_id?: string; metadata?: Record<string, unknown> }` — `metadata` is an equality match
against the denormalized `session_metadata` on the record, so a multi-tenant notification worker
binds to only its own sessions (same convention as the
[session-manager triggers](session-manager.md#trigger-types-emitted)). Delivery is at-least-once
and unordered (see [README § Trigger delivery](README.md#trigger-delivery)); `list_pending` is the
reconciliation read.

- **`approval::pending-created`** — a call was held and its inbox record written. Fires
  asynchronously after the hook returns `hold` — never on the dispatch hot path. Bind notification
  workers here (push, email, Slack, PagerDuty, …).
  - Payload: `PendingApprovalRecord & { status: "pending" }`.
- **`approval::pending-resolved`** — a pending call left the inbox. Emitted exactly once per record
  (gated on the record delete — see
  [Deletion is the emit gate](#deletion-is-the-emit-gate)). Lets UIs clear badges and notification
  workers send "resolved" follow-ups.
  - Payload:

```typescript
type PendingResolvedEvent = {
  session_id: string;
  turn_id: string;
  function_call_id: string;
  function_id: string;
  outcome: "allow" | "deny" | "timeout" | "aborted";
  reason?: string;              // operator-supplied on deny
  decided_by?: string;          // the approval::resolve caller's stamped name; absent when no decision settled it
  session_metadata?: Record<string, unknown>;  // tenancy routing, from the record
  resolved_at: number;
};
```

### Triggers bound

Five bindings — the first is the gate itself; three of the rest exist to enforce the
[state lifecycle](#state-lifecycle):

- **`harness::hook::pre_trigger`** ([harness](harness.md#hooks)) → `approval::gate` — the
  synchronous hook binding itself (`functions` filter, `timeout_ms`, `on_error: "fail_closed"`;
  see [The `approval::gate` hook](#the-approvalgate-hook)).
- **`configuration`** on `configuration_id: "approval-gate"` → `approval::on-config-change` —
  reload deployment defaults reactively (replaces the prior deployment's
  `approval::on_harness_config` binding on the harness entry).
- **`session::deleted`** ([session-manager](session-manager.md#trigger-types-emitted)) →
  `approval::on-session-deleted` — purge `approval_settings/<sid>` and every
  `approval_pending/<sid>/*` record. This is the cascade the prior deployment lacked (its
  console-side `clearApprovalSettings` helper was never wired to a delete flow); session-manager
  needs no change — the event already exists.
- **`harness::turn-completed`** ([harness](harness.md#trigger-types-emitted)) →
  `approval::on-turn-completed` — purge the turn's pending records when it goes terminal; covers
  `harness::stop` cancellation cascades and failed turns without polling `harness::status`.
- **`cron`** (engine trigger, ~60s) → `approval::sweep` — the expiry backstop.

## Standalone use: notification workers

The inbox triggers make "tell a human something needs them" a composition, not a feature of this
worker:

```typescript
// notify-worker: bind at startup
iii.registerFunction("notify::on-approval-pending", async (evt) => {
  // evt is PendingApprovalRecord — self-sufficient for notification copy:
  // function id, redacted args excerpt, session title, expiry.
  await sendPush({
    userId: evt.session_metadata?.owner,
    title: `Approval needed: ${evt.function_id}`,
    body: evt.session_title ?? evt.session_id,
    expiresAt: evt.expires_at,
  });
});
iii.registerTrigger({
  type: "approval::pending-created",
  function_id: "notify::on-approval-pending",
  config: { metadata: { owner: "u_1" } },   // optional tenancy filter
});
```

After a restart (missed events), a notification worker reconciles with one
`approval::list-pending` call. Records carry everything a row needs (title, function, redacted
args, expiry) — no per-row round-trips.

---

## API Reference

Shared types (`ContentBlock`) are defined in
[README.md § Cross-cutting contracts](README.md#cross-cutting-contracts).
`HookInput` / `HookOutput` are defined in [harness.md § Hooks › Contract](harness.md#contract).

### Wire types

```typescript
type PermissionMode = "manual" | "auto" | "full";

type AlwaysAllowEntry = {
  function_id: string;
  granted_at: number;                    // ms epoch
  granted_by: "user_click" | "seed";     // "seed": copied from always_allow_seed on first mutation
};

// The stored per-session record (scope approval_settings). Reads compute the
// effective settings from configuration defaults when no record exists.
type ApprovalSettings = {
  mode: PermissionMode;
  always_allow: AlwaysAllowEntry[];      // consulted only in auto mode
  approved_always: AlwaysAllowEntry[];   // consulted in every mode
  mode_set_at: number;                   // ms epoch
};

type ApprovalGateConfigValue = {
  default_mode: PermissionMode;          // default "manual"
  always_allow_seed: string[];           // default []
  pending_timeout_ms: number;            // default 1_800_000
};
```

### `DenialEnvelope`

The structured denial shape, rendered into `is_error` function_results (resolve-deny delivers it as
`details` plus a text rendering; hook-level denies surface its `reason` through the harness):

```typescript
type DenialEnvelope = {
  schema_version: 1;
  status: "denied";
  denied_by: "permissions" | "user" | "gate_unavailable";
  function_id: string;
  rule_id?: string;                      // yaml rule id on permissions denials
  rule_action?: "deny";
  matched_constraint?: { field: string; operator: string; value: unknown };
  args_excerpt?: unknown;                // redacted (see Redaction)
  reason: string;                        // human/model-readable explanation
};
```

`reason` strings are written for the model as much as the human ("… Try different arguments or use
a different function.") — the denial is information the agent can adapt to, not just a wall.

### `PendingApprovalRecord`

The inbox payload — shared by both triggers, `list_pending`, and `get_pending`. Self-describing
(all ids inside the value) and notification-safe (arguments pass through redaction):

```typescript
type PendingApprovalRecord = {
  session_id: string;
  turn_id: string;
  function_call_id: string;
  function_id: string;
  arguments_excerpt: unknown;       // redacted — safe to forward to notification channels
  pending_at: number;               // ms epoch
  expires_at: number;               // pending_at + pending_timeout_ms

  // Denormalized session context — soft-fetched via session::get at hold time;
  // fields omitted when the fetch fails or session-manager is absent.
  session_title?: string;
  session_description?: string;
  session_metadata?: Record<string, unknown>;  // tenancy + routing (trigger config filter target)

  // Turn context, from HookInput.
  depth: number;                    // sub-agent depth (0 = top-level)

  // Optional: first text block of the assistant message that contained this
  // function_call — notification copy without opening the transcript. Best-effort.
  assistant_excerpt?: string;

  // Whether arguments_excerpt shows the arguments whole. Absent from older records.
  arguments_complete?: boolean;
  // The worker that put the call in the inbox (`harness` for a harness turn);
  // not the harness checkpoint's `held_by`, which names the hook function.
  held_by?: string;
  // Inbox only, never stored: whether the gate holds the call (fields above
  // then come from its own copy), and, from get-pending with full_arguments,
  // the arguments whole with credential-named values hidden.
  held_by_gate?: boolean;
  arguments?: unknown;
};
```

`session_id` and `function_call_id` MUST NOT contain `/` — it is the reserved key separator in the
`approval_pending` scope; the gate validates at the boundary.

### `approval::gate`

The `pre_trigger` hook (see [The `approval::gate` hook](#the-approvalgate-hook)). Called by the
harness only; input/output are the harness hook contract.

- Invocation: **sync** (in the harness trigger path; budget = the binding's `timeout_ms`)

### `approval::resolve`

Apply a human decision to a held call (see [Decision flow](#decision-flow-approvalresolve)).

- Invocation: **sync**

```typescript
type ResolveRequest = {
  session_id: string;
  function_call_id: string;
  decision: "allow" | "deny";
  reason?: string | null;          // surfaced to the model on deny
  pending_at?: number | null;      // the record's, as shown: the answer settles that hold only
};
type ResolveResponse = {
  resolved: boolean;               // false: unknown/already-resolved call, or held at another pending_at
  turn_resumed?: boolean;          // passthrough from harness::function::resolve
};
```

Errors: `approval/invalid_payload` (bad shape, or `/` in ids); `approval/not_a_decider` (the
caller is not in `deciders`, see [Who decides](#who-decides)). An unknown
`{ session_id, function_call_id }` is **not** an error — it returns `{ resolved: false }`
(duplicate decisions race benignly; see idempotency notes above).

### `approval::list-pending`

The pending inbox. Filters apply worker-side over the live scope (cheap — the scope only ever
holds live records). `metadata` is an equality match against `session_metadata` (tenancy, same
semantics as [`session::list`](session-manager.md#sessionlist)).

- Invocation: **sync**

```typescript
type ListPendingRequest = {
  session_id?: string;
  metadata?: Record<string, unknown>;
  limit?: number;                  // default 50
  cursor?: string;                 // opaque
};
type ListPendingResponse = {
  pending: PendingApprovalRecord[];   // ordered by pending_at ascending
  next_cursor?: string;
};
```

### `approval::get-pending`

- Invocation: **sync**

```typescript
type GetPendingRequest = {
  session_id: string;
  function_call_id: string;
  full_arguments?: boolean;        // also `pending.arguments`, whole; only for a caller in `deciders`
};
type GetPendingResponse = { pending: PendingApprovalRecord } | null;  // null: resolved or unknown
```

### `approval::set-mode`

Set the session's permission mode. First mutation materializes the settings record from the
current configuration defaults (see
[lazy seeding](#approval_settingssession_id--per-session-settings)).

- Invocation: **sync**

```typescript
type SetModeRequest = { session_id: string; mode: PermissionMode };
type SetModeResponse = { settings: ApprovalSettings };
```

### `approval::add-always-allow` / `approval::remove-always-allow`

Curate the session's auto-mode trust list. Add is idempotent on `function_id`; remove of an absent
entry is a no-op. Removing a `granted_by: "seed"` entry works like any other — the stored record
overrides the deployment seed from first mutation on.

- Invocation: **sync**

```typescript
type AlwaysAllowMutationRequest = { session_id: string; function_id: string };
type AlwaysAllowMutationResponse = { settings: ApprovalSettings };
```

### `approval::approve-always`

Record a per-session "approve always" grant (honoured in **every** mode). Typically called by the
console from an approval prompt, right after an `approval::resolve { decision: "allow" }` that
answered `resolved: true`.

- Invocation: **sync**

```typescript
type ApproveAlwaysRequest = { session_id: string; function_id: string };
type ApproveAlwaysResponse = { settings: ApprovalSettings };
```

### `approval::get-settings`

Read the session's **effective** settings. Never writes (lazy seeding happens on mutation, not on
read).

- Invocation: **sync**

```typescript
type GetSettingsRequest = { session_id: string };
type GetSettingsResponse = {
  settings: ApprovalSettings;
  source: "stored" | "defaults";   // whether a per-session record exists
};
```

### `approval::receipt::consume`

Take the receipt an allow left for exactly this call, once (see
[Approval receipts](#approval-receipts)). Denied to agents by the gate, as every `approval::*`
function; a caller that reaches it another way can spend a receipt, never make one.

- Invocation: **sync**

```typescript
type ConsumeReceiptRequest = {
  session_id: string;              // the harness's __harness_session stamp
  function_id: string;             // the function that was called
  arguments: unknown;              // the arguments it received, whole
  namespace?: string | null;       // where it runs; absent = the implicit namespace
};
type ConsumeReceiptResponse = {
  approved: boolean;               // true once, for the first consume of a live receipt
  decided_at?: number;             // ms epoch of the allow, when approved
  decided_by?: string;             // the stamped name of the caller that recorded it, when approved
  // Why not, when not approved: no allow of this function in this session is in
  // flight; an earlier consume took this receipt (same namespace) while its release still
  // runs (after it ends: no_allow); this function was allowed with other arguments; or
  // this call was allowed by a caller only `*` in `deciders` admits.
  refused?: "no_allow" | "used" | "arguments_changed" | "decider_not_named";
};
```

Errors: `approval/invalid_payload` (`/` in `session_id`, an empty `function_id` or namespace).

### `approval::clear-settings`

Drop the session's stored settings record (the session reverts to configuration defaults). Also
invoked internally by `approval::on-session-deleted`.

- Invocation: **sync**

```typescript
type ClearSettingsRequest = { session_id: string };
type ClearSettingsResponse = { cleared: boolean };
```

---

## Redaction

`arguments_excerpt` on pending records and `args_excerpt` on denial envelopes pass through a
recursive redaction walk before leaving the worker: values under the credential-named keys that
are hidden from the [policy](#yaml-policy-dependency), and under `page_token` and `*_page_token`,
are replaced with `<redacted>` (a `true`, `false` or `null` stays), strings are clipped to 256 code
points, and recursion is depth-capped (hostile self-referential args cannot overflow). The walk
never mutates its input. This is what makes pending records safe to forward to notification channels
(push payloads, Slack messages) without leaking call arguments.

## Human-only defense

All `approval::*` and `configuration::*` functions are operator surfaces — an agent that could call
`approval::set-mode` or `approval::resolve` would approve its own calls, and one that could call
`configuration::set` could rewrite the gate's own entry. Defense in depth:

1. **Agent exposure** (primary): deny all `approval::*` and `configuration::*` to in-run agents
   (below).
2. **Inside the gate** (backstop): `approval::gate` unconditionally denies any dispatch targeting
   `approval::*` with rule `human_only_function` — even under `mode: "full"` and even when the
   dispatch policy is `allow: ["*"]`. The settings RPCs are reached only through user-initiated
   console calls, which never pass through the trigger pipeline. `configuration::*` is not
   human-only: while `never` or `always_ask` is non-empty, the gate denies its writes (`set`,
   `ensure`, `register`, `migrate`) in every mode with rule `floor_protects_itself`; without a
   floor, a `configuration::*` call walks the ladder like any other, and agent exposure is the
   only defense.

## Yaml policy dependency

The fallback step asks the function named by `policy.function_id` (for example
`policy::check_permissions`, the deployment's `iii-permissions.yaml` rule engine) about a call no
configuration rule matched. The floor and the inline `rules` come first: they are the operator's explicit lines,
and the policy decides the rest. The gate calls it in its own namespace with
`{ function_id, namespace?, session_id, args }` under `policy.timeout_ms` (default 2000). `args`
are whole except that values under credential-named keys become `"<redacted>"`. The key is
lowercased and stripped of `-` and `_`, then matched on its ending (`password`, `secret`, `token`,
`apikey`, `privatekey`, `auth`, `authorization`, `credentials`, `cookie`, …), so `accessToken` and
`x-api-key` are caught while `max_tokens` is not; the [redaction](#redaction) of the pending record
uses the same names. A value the called function's registered request schema marks
`"writeOnly": true` is replaced too, whatever its key (`secrets::set`'s `value`): the gate reads the
schema with `engine::functions::info` before it asks, within the policy's budget, and replaces every
value when it cannot read or fully walk it; a policy `allow` on values replaced that way holds the
call. A credential inside a value (a header in a shell command) is not
found. Nothing else is clipped or cut, since a policy that judges arguments must see all of them, or
a call padded past a clip slips by it.

Replies map `allow` → continue, `deny` → deny (permissions envelope, with `rule_id` /
`matched_constraint`; the policy's id when `rule_id` is missing), `needs_approval` → hold;
**a reply without a valid `decision` degrades to `needs_approval`** (a human look is the safe
reading of "don't know"; only the strings count, never a map such as `{"allow": null}`), while a malformed optional field is dropped, so it never turns a `deny`
into a hold. **Transport failures and timeouts fail closed** to `deny` (`gate_unavailable`) — a
crashed policy worker must not wave calls through *or* pile up unattended holds. The policy's
`reason` and `rule_id` reach the model on one line, clipped to 256 code points; a transport error
stays in the gate's log, and the model reads only that the policy did not answer. The gate waits
`timeout_ms` and no longer; the policy call carries the same deadline and runs as a task of its
own, so it still ends at that deadline, dropping its waiting reply, after the gate stopped waiting.

`approval::evaluate` runs the same ladder, with two differences, both from the same cause: a
policy `allow` reports `needs_approval`, and an `always_ask` call with an `approved_always` grant
reports a hold rather than `allow` while a policy applies or a `rules` line for the function
constrains arguments (the real call may meet the policy's deny, or a deny the probe's arguments
missed). A probe's arguments are a placeholder or an observer's binding, not those of the
call that will run, and a policy may judge arguments, so its `allow` cannot authorize anything that
runs unattended; that is also what the gate without a policy answers for an unmatched probe.

`policy.timeout_ms` must be below 4000: the harness gives the hook 5000 ms and fails closed past
them, and after a `needs_approval` the gate still has to write the pending record before it returns
`hold`. `policy.function_id` must not be an `approval::*` function (`approval::evaluate` runs the
same ladder and would ask the policy again). Both are refused like any invalid configuration.

Optional dependency: without `policy`, a call no rule matched holds, as the shipped gate always
did. With `policy` set and its function absent, such a call is denied as `gate_unavailable`. The
gate does not own or parse `iii-permissions.yaml` itself — the rule engine is its own surface.

Note the layering: the harness's fail-closed **glob policy** runs before the hook (coarse,
structural); the gate's **permission model** runs inside the hook (per-session, human-centric);
the **policy function** is the gate's fallback (deployment-wide, argument-aware). Narrowing only,
at every layer.

## State

| Scope | Key | Value | Written | Deleted |
|---|---|---|---|---|
| `approval_pending` | `<session_id>/<function_call_id>` | [`PendingApprovalRecord`](#pendingapprovalrecord) | in-hook, before `hold` returns | resolve · turn terminal · session deleted · sweep (`expires_at`) — see [State lifecycle](#state-lifecycle) |
| `approval_settings` | `<session_id>` | [`ApprovalSettings`](#wire-types) | first user mutation (lazy — reads never write) | `session::deleted` · `approval::clear-settings` |

The legacy `approvals` decision scope is gone (see [Decision flow](#decision-flow-approvalresolve));
pending **trigger** mechanics (`calls[id].state = "pending"`, `held_by`) live on the harness turn
record, which remains the loop's source of truth (see
[harness.md § State](harness.md#state)) — the inbox is a denormalized index over it, authoritative
only for "what needs human attention right now".

## Dependencies

- `harness` — the `harness::hook::pre_trigger` trigger type (the gate's binding) and
  [`harness::function::resolve`](harness.md#harnessfunctionresolve) (`execute` on allow, `deliver`
  on deny/timeout). Binds [`harness::turn-completed`](harness.md#trigger-types-emitted) for
  terminal-turn cleanup.
- `state` — the two scopes above. Approval receipts are kept in the gate's memory, not in
  `state` (see [Approval receipts](#approval-receipts)).
- `configuration` (soft) — the `approval-gate` entry; built-in defaults apply without it.
- `session-manager` (soft) — `session::get` for denormalized context at hold time;
  [`session::deleted`](session-manager.md#trigger-types-emitted) for cascade cleanup. Without it,
  records carry no session context and settings rely on `approval::clear-settings` for cleanup.
- The `policy.function_id` function, e.g. `policy::check_permissions` (optional) — the yaml rule
  engine; configured but unreachable → fail-closed deny.
- Engine `cron` trigger — the sweep.
- Registers two custom trigger types (`approval::pending-created`, `approval::pending-resolved`)
  and emits through the engine (see [README § Trigger delivery](README.md#trigger-delivery)).

## Agent exposure

Deny-by-default for in-run agents (see [README § Security model](README.md#security-model)):

- **Deny: all `approval::*`** — `resolve` (an agent approving its own held calls), every settings
  RPC (self-escalation: flip itself to `full`, allow-list its next call), `gate` (only the harness
  invokes it, via the configured hook binding), and the internal trigger handlers.
- **Deny: `configuration::*`** — the `approval-gate` entry is operator-controlled deployment
  policy. The gate itself denies the writes only while a floor is set (see
  [Human-only defense](#human-only-defense)).
- **Operator reads, not agent reads:** `approval::list-pending` / `approval::get-pending` are
  console/notification surfaces. Read-only and redacted, but they enumerate held calls across
  sessions — the same multi-tenant leak caveat as
  [`session::list`](session-manager.md#agent-exposure); keep them off agent allow-lists.

## Boundaries

- Does **not** run the agent loop, park turns, or execute approved functions — the harness owns
  dispatch end to end; the gate only answers hooks and calls `harness::function::resolve`.
- Does **not** store transcripts, decisions, or resolved-approval history — the transcript and
  `pending_resolved` events are the audit trail; the inbox holds live records only (see
  [State lifecycle](#state-lifecycle)).
- Does **not** own or evaluate `iii-permissions.yaml` — it consults the configured policy function
  (e.g. `policy::check_permissions`) and treats the rule engine as a sibling surface.
- Does **not** send notifications — it emits triggers; notification workers compose on top (see
  [Standalone use](#standalone-use-notification-workers)).
- Does **not** widen the dispatch policy — `pre_trigger` runs after the harness's fail-closed
  globs; gating "everything" is a dispatch-policy choice (`allow: ["*"]`), not a gate feature.

## Prior art & migration

The implemented stack (`harness/src/approval-gate/` + the consult/wake halves living in
`turn-orchestrator`) proves the permission semantics this spec ports; its wire mechanics map onto
greenfield primitives as follows. The implementation-era docs
([`harness/docs/workers/approval-gate.md`](../../harness/docs/workers/approval-gate.md), including
its "Pending-approval signalling" approach of deriving pending state from turn records) are
superseded by this spec.

| Current implementation | Greenfield |
|---|---|
| `consultBefore` inline in turn-orchestrator | `approval::gate` `pre_trigger` hook, bound as a `harness::hook::pre_trigger` trigger |
| `approval::resolve` → `state::set approvals/<sid>/<cid>` (write-only scope, **never deleted**) | `approval::resolve` → `harness::function::resolve`; **no decision records** |
| `turn::on_approval` state trigger + `function_awaiting_approval` FSM wake | harness deferred trigger + `action: "execute"` release |
| `awaiting_approval[]` on the turn record | `calls[id].state = "pending", held_by` on the harness turn record |
| Approved call executed by the orchestrator's FSM | released call executed by the harness dispatch pipeline (`post_dispatch` hooks included) |
| `harness.permissions.default_mode` (implementation-era harness entry) + `approval::on_harness_config` | own `approval-gate` configuration entry + `approval::on-config-change` |
| Settings record written eagerly with defaults | lazy seeding — first mutation writes; reads never write |
| Console `clearApprovalSettings` helper (defined, never wired) | `session::deleted` trigger binding purges settings + pending records |
| No pending signal; console derives from `turn_state_changed` + `awaiting_approval[]` | `approval::pending-created` / `pending_resolved` triggers + `approval_pending` inbox |
| No global pending list | `approval::list-pending` / `approval::get-pending` |
| No timeout for abandoned holds (parked turns stuck forever) | `expires_at` + gate sweep, harness pending sweep as second backstop |
