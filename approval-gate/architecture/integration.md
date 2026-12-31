# approval-gate integration contract

For authors of workers and clients that call `approval::*` or observe its
event functions: the console's approval UI, notification workers, the
harness, dashboards. Maintainer internals live in
[internals.md](internals.md); spec authority is
[tech-specs/2026-06-agentic/approval-gate.md](../../tech-specs/2026-06-agentic/approval-gate.md)
(§ API Reference for full request/response types — this file is the
operational contract).

## Function surface

| Function | Caller | Purpose |
|---|---|---|
| `approval::gate` | harness only (the target of this worker's observer of `harness::hook::on-pre-call`) | The hook: `HookInput` → `{ decision: "continue" \| "deny" \| "hold" }`. Never call directly. |
| `approval::filesystem-access-watch` | harness only (the target of this worker's observer of `harness::hook::on-post-call`) | The post-call hook: `HookInput` with the function result → `continue` or a `filesystem_access` hold. A call whose own card waits for an answer keeps that card. Never call directly. |
| `approval::resolve` | a caller `deciders` names (default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`) | Apply a decision to a held call: `{ session_id, function_call_id, decision: "allow" \| "deny", reason?, namespace?, pending_at? }` → `{ resolved, turn_resumed? }`. It answers once the released call is over, so give an `allow` time. `pending_at` names the request the answer is for: that of the record the person was shown. Send it whenever a person decides; when the call is held at another time by then, the answer changes nothing. `namespace` echoes the held call's namespace (the pending record's `namespace`); an `allow` without the echo is refused for a call held in another namespace (`namespace` set and different from `implicit_namespace`). `deny` never needs it. On a `filesystem_access` record, `allow` also takes `access_duration` (`once` \| `session` \| `always`); for a call held in another namespace, session and always last one call: the folder grant never reaches this namespace's shell or session roots. |
| `approval::list-pending` | console / notification workers | The inbox: filters `session_id?`, `metadata?` (subset-equality tenancy match), `limit?` (default 50), opaque `cursor?`; ordered by `pending_at` asc. |
| `approval::get-pending` | console | One record or `null`. With `full_arguments: true`, only a caller `deciders` names. |
| `approval::set-mode` | a caller `deciders` names (default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`) | `manual` / `auto` / `full`. |
| `approval::add-always-allow` / `remove-always-allow` | a caller `deciders` names (default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`) | Curate the auto-mode trust list (idempotent add / no-op remove). `namespace?` is the namespace the entry covers (absent = the implicit namespace); add and remove match the exact `(namespace, function_id)` pair, so a remove without it leaves a namespaced entry in place. |
| `approval::approve-always` | a caller `deciders` names (default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`) | Per-session grant honoured in **every** mode; for an "Approve always" button, call it after a `resolve { decision: "allow" }` that returned `resolved: true`, so a late answer leaves no grant. Pass the pending record's `namespace`: the grant's `namespace` and `function_id` are compared exactly (a `*` in the id is a plain character, not a glob); one sent without `namespace` covers only the implicit namespace, not the namespace the prompt showed. |
| `approval::let-through` | a caller `deciders` names (default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`) | Say that the session's own limits (the harness's `functions.ask`) do the asking in it: `{ session_id, limits }`. It answers only the hold of a call that `never`, `always_ask`, the mode, the `rules` and the `policy` left undecided, while the harness says that the session has limits. |
| `approval::receipt::consume` | the released function's own worker (`harness` and `mcp-server` get `no_allow`) | `{ session_id, function_id, arguments, namespace? }` → `{ approved, decided_at?, decided_by?, refused? }` (`refused`: `no_allow` \| `used` \| `arguments_changed` \| `decider_not_named`): take, once, the receipt a person's `allow` through `approval::resolve` left for exactly these arguments. See [Approval receipts](#approval-receipts). |
| `approval::get-settings` | console | Effective settings + `source: "stored" \| "defaults"`. Never writes. |
| `approval::clear-settings` | a caller `deciders` names (default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`) | Drop the stored record; revert to deployment defaults. |
| `approval::on-config-change` / `on-session-deleted` / `on-turn-completed` | targets of this worker's observers of `configuration::on-updated`, `session::on-deleted`, `harness::on-turn-completed` | Internal — never call directly. |

Errors use `code: message` with codes `approval/invalid_payload`,
`approval/state_unavailable`, `approval/harness_unavailable` and
`approval/not_a_decider` (a decision function's caller is not in
`deciders`). An unknown
`{ session_id, function_call_id }` on `resolve` is **not** an error — it
returns `{ resolved: false }` (duplicate decisions race benignly), and so does
a `pending_at` that is not the held record's, or one whose call the harness no
longer waits on.
`session_id` / `function_call_id` must not contain `/`.

## Event functions

`approval::on-pending-created` and `approval::on-pending-resolved` are
private functions: only this worker calls them, and anyone may observe them.
Each handler returns the event it is called with, so an observer's `input`
and `output` are both the event. Neither takes args; select events with
filters. The worker calls each function only while something observes it.
iii's delivery is fire-and-forget, at-most-once (drops are counted per
function and reason) and **unordered** — reconcile with one
`approval::list-pending` call after a restart or a gap.

### `approval::on-pending-created`

A call was held and its inbox record written. Called asynchronously after the
hook returns `hold` — never on the hook's hot path.

Event: the `PendingApprovalRecord` plus `status: "pending"` — ids
(`session_id`, `turn_id`, `function_call_id`, `function_id`), redacted
`arguments_excerpt`, `pending_at`, `namespace` / `implicit_namespace` (the call's namespace and the
caller's own, so a surface can show where the call runs), denormalized
`session_title` / `session_description` / `session_metadata` (omitted when
session-manager was unreachable at hold time), sub-agent `depth`, `kind`,
`arguments_complete` (whether the excerpt shows the arguments whole), `held_by`
(the worker that put the call in the inbox, `harness` for a harness turn)
and, for a `filesystem_access` hold, `access_request`. The optional
`approved` field is `true` only while `approval::resolve` resumes an allowed
`function` call, so a later gate binding of the same call in the same turn
continues; it is absent (false) on a new hold.
Self-sufficient for notification copy — no follow-up reads needed, and safe
to forward to push/Slack payloads (arguments are redacted and clipped).

### `approval::on-pending-resolved`

A pending call left the inbox. Called **exactly once per record** — your
badge-clearing logic can trust it. Event: ids plus
`outcome: "allow" | "deny" | "aborted"`, operator `reason` (deny
only), `decided_by` (the caller of `approval::resolve`, by the name the engine
stamps; absent when no decision settled the call), `session_metadata`,
`resolved_at`.

### Observing them

| Select | Filter |
|---|---|
| one session | `{ "input.session_id": { "$eq": "s_1" } }` |
| one tenant (subset of `session_metadata`) | `{ "input.session_metadata.owner": { "$eq": "u_1" } }`, one entry per key |

```ts
iii.observe(
  {
    function_id: 'approval::on-pending-created',
    filters: { 'input.session_metadata.owner': { $eq: 'u_1' } },
    capture: ['output'],   // the target reads the event as payload.output
  },
  'notify::approval-requested',
)
```

A multi-tenant notification worker observes with its tenancy keys and
receives only its own sessions' events. An observer that passes args is
refused with `INVALID_ARGS`.

## The decision flow, end to end

```mermaid
sequenceDiagram
  participant H as harness
  participant AG as approval-gate
  participant UI as console
  participant N as notify worker
  H->>AG: approval::gate (harness::hook::on-pre-call)
  AG-->>H: { decision: "hold", pending_timeout_ms: 0 }
  AG--)N: approval::on-pending-created
  UI->>AG: approval::resolve { decision: "allow" }
  AG->>H: harness::function::resolve { action: "execute" }
  Note over H: re-enqueue turn; run the released call through the remaining call pipeline
  AG--)N: approval::on-pending-resolved { outcome: "allow" }
```

On `deny`, the gate calls `harness::function::resolve` with
`action: "deliver"`, `is_error: true`, a text rendering of the reason in
`content`, and the full `DenialEnvelope` in `details` — the model sees it
and can adapt.

## Approval receipts

A receipt tells a function that a named connection allowed exactly this call.
That is not proof of a person: a connection chooses its own name, and the
engine does not authenticate it. Do not make a receipt the only guard before an
action that cannot be undone (a payment, a message sent as someone). To use one:

1. Put the function in the floor's `always_ask`, so every call to it is held
   in every mode.
2. Name the connections people allow from in the gate's `deciders`, such as
   `iii-cli:call`. An allow by a caller only `*` admits is no proof.
3. At the top of its handler, call `approval::receipt::consume` with the
   session (the harness's `__harness_session` metadata stamp), its own id,
   the arguments it received (as received; the engine's `_caller_worker_id`
   is ignored), and its namespace (absent for the implicit one). Refuse
   unless the answer is `approved: true`.

Only `approval::resolve` issues a receipt: for an `allow` of a held
`function` call the floor does not refuse, just before the release, keyed
`<session_id>/<function_id>/<arguments_digest>` in the gate's memory (never
in `state`, where anything with `state::set` could forge one). The gate
withdraws it when the harness's release call ends (or the gate stops waiting
for it, after an hour), so the function must consume during its own run, best
before it does anything. Each allow issues its own receipt. A `deny`, a grant (`approved_always`), mode
`full`, an `allow` rule, a policy `allow` and a call left to the session's own
limits (`approval::let-through`) leave none: calls a grant lets
through are refused by such a function, and an "approve always" prompt still
gives the call it releases a receipt, since it goes through `resolve`. A
second consume, or one with any argument changed, answers `false`. Do not
treat a call's presence in `approval::list-pending` as approval: the record
is there while the person decides.

The digest is `sha256:<hex>` of the arguments' JSON with keys sorted by
UTF-8 bytes, no whitespace, integral numbers within ±2^53 as integers and
everything else as `serde_json` writes it, with a top-level
`_caller_worker_id` left out. It is unsalted and taken before redaction, so
it stays in the gate's memory: no record, inbox answer or event carries it. `consume` answers `false` when a hook after
the gate changed the arguments, or the harness stamped them at release (it
re-stamps `fs_scope` on `shell::*` / `coder::*` calls).

A receipt vouches for the arguments the gate intercepted, from its own copy
of the call. The harness runs the arguments in its turn record, in public
state, so a worker that rewrites them there makes `consume` refuse, never
pass. Only an allow by a caller that an entry of the gate's `deciders` other
than `*` names counts: with the default `["*"]` a function that asks gets
`decider_not_named`, so tell the operator to name one. `decided_by` is that
caller; record it with what the function did. A name is a connection, not a person: an agent that runs `iii call` arrives as
a person at a terminal does. Name only connections agents cannot use,
and keep agents from `state::*` writes. `harness` and `mcp-server` get `no_allow`
from `approval::receipt::consume` and take nothing; another
caller can spend a receipt (refusing the call), never make one. Receipts
live in one gate process: run one gate per engine.

A person who decides on a call whose `arguments_complete` is `false` can read
the arguments whole with `approval::get-pending` and `full_arguments: true`
(only a caller in `deciders` gets them; credential-named values stay
hidden).

## Harness contract

What the harness provides — and what this worker assumes, faked in-process
by the test suites when the harness binary is not available:

- **`harness::hook::on-pre-call`.** The worker observes it with
  `approval::gate` at startup, with args
  `{ functions: ["*"], timeout_ms: 5000, on_error: "fail_closed" }` (fixed —
  not in the configuration entry). The harness calls the gate through that
  observer synchronously and treats the return value as `HookOutput`.
- **`harness::hook::on-post-call`.** The worker observes it with
  `approval::filesystem-access-watch`, with args
  `{ functions: ["shell::*", "coder::*"], timeout_ms: 5000, on_error: "fail_open" }`.
- **`harness::function::resolve`** accepting
  `{ session_id, turn_id, function_call_id, action: "execute" }` (release a
  held call) and `{ ..., action: "deliver", is_error, content, details }`
  (settle with a result), idempotent on the deterministic entry id,
  returning `{ resolved, turn_resumed }`. The harness takes either for a
  call this worker holds only from the connection that registered
  `approval::gate`, in its own namespace; any other caller gets
  `function.resolve_not_holder`. This worker sends `fs_scope` with every `allow`
  of a folder request and with nothing else: an `execute` that carries it
  leaves a call `approval::gate` holds waiting (`resolved: false`).
- **`harness::on-turn-completed`** with at least `turn_id` in the event
  (terminal-turn purge).

The observers stay `pending` while the harness is not running and become
active when it registers its functions, so the start order of the two
workers does not matter. The `pre_call` ordering caveat from the spec
applies: hooks run *after* the harness's fail-closed allow/deny globs — a
deployment that wants everything gated sets a broad function policy and lets
the gate hold/deny.

## Deployment notes

- **session-manager** (soft): provides hold-time context and the
  `session::on-deleted` cascade. Without it, records carry no session context
  and settings cleanup relies on `approval::clear-settings`.
- **Configuration (required)**: the worker's config — the approval defaults
  (`default_mode`, `rules`) — lives in the `approval-gate` configuration entry; there is **no
  `config.yaml`**. It is a required boot dependency: a failed register/fetch
  aborts startup. `configuration::set` replaces the **whole** value —
  read-merge-write to edit one field. When `rules` is omitted, the built-in
  shipped defaults apply. Every field hot-reloads via snapshot swap.
- **Policy function (optional)**: set `policy.function_id` to have the gate
  ask a function of your own about a call no inline rule matched. It is
  called in the gate's namespace with
  `{ function_id, namespace?, session_id, args, args_withheld? }` (args
  whole, credentials replaced: values under credential-named keys, values
  the called function's registered request schema marks `writeOnly`, and
  every value when that schema cannot be read or walked through, in which
  case `args_withheld: true` says so and an `allow` holds the call instead
  of letting it run) and must answer
  `{ decision: "allow" | "deny" | "needs_approval", reason?, rule_id?, matched_constraint? }`
  within `policy.timeout_ms` (default 2000, below 4000 so a hold still fits in
  the hook's 5000 ms). An answer without a valid `decision` holds the call; no
  answer denies it (`gate_unavailable`). `approval::evaluate` asks it too, so
  the policy must not change anything when asked; an `approval::*` function
  is refused as the policy.
- **Floor (optional)**: `never` lists function patterns agents may not call
  in any mode (denied even under `full`, whatever the grants); `always_ask`
  lists patterns a person approves every time (held even under `full` and
  `auto`; only an `approved_always` grant for the exact function lets a call
  through, and a call whose first matching inline rule is a `deny`, or that
  no inline rule matches and the policy denies or cannot answer for, stays
  denied). A held call a person allowed is the exception: on its resume, a
  later binding of the gate does not ask the policy again, so a policy that
  would now deny it does not stop it; `never`, the configuration-write
  guard and a matching inline deny still do. Patterns use
  the `rules` grammar without `!` or whitespace. A list with a bad pattern is refused whole:
  boot fails on a stored value with one (a `--config` seed with one fails to
  load, which stops a first boot), a reload keeps the last good
  configuration (a `null` entry included), and the schema refuses the common mistakes at the form.
  While either list is non-empty, the gate denies `configuration::set`,
  `ensure`, `register` and `migrate` to agents in every mode, so no agent
  rewrites the entry that holds the floor through them. Anything else that
  can change the stored entry (its files, through a shell) is the
  deployment's to keep away from agents, or in `never`.
  An `approved_always` grant lifts `always_ask` for its function in that
  session whenever it was made, before the function joined `always_ask` too.
  Grants come from `approval::approve-always`: the console's "approve always"
  on a prompt, or any other caller outside an agent's turn that can reach it
  (and anything that can write the `approval_settings` state scope). A pending
  record does not say why a call was held, so a console cannot single out an
  `always_ask` prompt. `approval::clear-settings` drops a session's grants.

## What not to do

- **Never expose `approval::*` or `configuration::*` to in-run agents.** An
  agent with `resolve` approves its own calls; with `set_mode` it
  self-escalates to `full`; with `configuration::set` it rewrites the gate's
  entry. The gate's backstop is partial: `human_only_function` denies
  `approval::*` in every mode, and the floor guard denies the
  `configuration::*` writes only while `never` or `always_ask` lists
  anything. Keep both off agent allow-lists.
- **Don't give agents `list_pending` / `get_pending` either**: read-only and
  redacted, but they enumerate held calls **across sessions** (same
  multi-tenant leak caveat as `session::list`).
- **Don't execute a held function yourself** after an allow — always go
  through `approval::resolve` so the harness runs the call through its
  remaining call pipeline (post-call hooks, redaction, checkpoints,
  provenance).
- **Don't persist approval history from the inbox** — records vanish on
  resolution by design. Observe `approval::on-pending-resolved` and keep
  your own log if your deployment needs one.
- **Don't poll `list_pending` for liveness** — observe the event functions;
  use `list_pending` for reconciliation and initial render.
