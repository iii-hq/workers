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
| `approval::resolve` | console / inbox UI (human-only) | Apply a decision to a held call: `{ session_id, function_call_id, decision: "allow" \| "deny", reason?, namespace?, pending_at? }` → `{ resolved, turn_resumed? }`. It answers once the released call is over, so give an `allow` time. `pending_at` names the request the answer is for: that of the record the person was shown. Send it whenever a person decides; when the call is held at another time by then, the answer changes nothing. `namespace` echoes the held call's namespace (the pending record's `namespace`); an `allow` without the echo is refused for a call held in another namespace (`namespace` set and different from `implicit_namespace`). `deny` never needs it. On a `filesystem_access` record, `allow` also takes `access_duration` (`once` \| `session` \| `always`); for a call held in another namespace, session and always last one call: the folder grant never reaches this namespace's shell or session roots. |
| `approval::list-pending` | console / notification workers | The inbox: filters `session_id?`, `metadata?` (subset-equality tenancy match), `limit?` (default 50), opaque `cursor?`; ordered by `pending_at` asc. |
| `approval::get-pending` | console | One record or `null`. |
| `approval::set-mode` | console (human-only) | `manual` / `auto` / `full`. |
| `approval::add-always-allow` / `remove-always-allow` | console (human-only) | Curate the auto-mode trust list (idempotent add / no-op remove). `namespace?` is the namespace the entry covers (absent = the implicit namespace); add and remove match the exact `(namespace, function_id)` pair, so a remove without it leaves a namespaced entry in place. |
| `approval::approve-always` | console (human-only) | Per-session grant honoured in **every** mode; for an "Approve always" button, call it after a `resolve { decision: "allow" }` that returned `resolved: true`, so a late answer leaves no grant. Pass the pending record's `namespace`: the grant's `namespace` and `function_id` are compared exactly (a `*` in the id is a plain character, not a glob); one sent without `namespace` covers only the implicit namespace, not the namespace the prompt showed. |
| `approval::let-through` | console, apps (human-only) | Say that the session's own limits (the harness's `functions.ask`) do the asking in it: `{ session_id, limits }`. It answers only the hold of a call that `never`, `always_ask`, the mode, the `rules` and the `policy` left undecided, while the harness says that the session has limits. |
| `approval::get-settings` | console | Effective settings + `source: "stored" \| "defaults"`. Never writes. |
| `approval::clear-settings` | console | Drop the stored record; revert to deployment defaults. |
| `approval::on-config-change` / `on-session-deleted` / `on-turn-completed` | targets of this worker's observers of `configuration::on-updated`, `session::on-deleted`, `harness::on-turn-completed` | Internal — never call directly. |

Errors use `code: message` with codes `approval/invalid_payload`,
`approval/state_unavailable`, `approval/harness_unavailable`,
`approval/mark_unavailable` (`approval::evaluate` only: whether a person must
allow the function could not be read, so there is no verdict). An unknown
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
session-manager was unreachable at hold time), sub-agent `depth`, `kind`
and, for a `filesystem_access` hold, `access_request`. For a function marked `needs_human: "each_time"`,
`each_time` is `true` and `summary` is the first paragraph of the function's own
description. Both are missing on a `filesystem_access` hold, when
`needs_no_human` lists the function and when the mark could not be read in time;
`summary` also when the function has no description. A function that names an
`approval_describe` has that function's answer about this very call as `summary`
instead, marked or not. `each_time` is `true` as well
for a write to the gate's own configuration entry. A `policy_reason` is
not in it: read it with `approval::get-pending` where the call is shown. The optional
`approved` field is `true` only while `approval::resolve` resumes an allowed
`function` call, so a later gate binding of the same call in the same turn
continues; it is absent (false) on a new hold.
Self-sufficient for notification copy — no follow-up reads needed, and safe
to forward to push/Slack payloads (arguments are redacted and clipped), but for
`summary`: leave it out where a worker's own words should not go. A worker's
sentence can repeat an argument unmasked.

### `approval::on-pending-resolved`

A pending call left the inbox. Called **exactly once per record** — your
badge-clearing logic can trust it. Event: ids plus
`outcome: "allow" | "deny" | "aborted"`, operator `reason` (deny
only), `decided_by?`, `session_metadata`, `resolved_at`.

`decided_by` is the name of the connection the decision came in by
(`iii-cli:call`, `browser:…`). It says where from by that name, not who gave it.
The gate sends the same to the harness, which keeps it as
`approval: { decision, by? }` in the `origin` of the call's result entry, so a
client can still show it after a reload. An answer about a folder is not noted
there: the note is about the call. A call allowed first and then refused by a
later hook has none.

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
  ask a function of your own about a call no inline rule matched, and about a
  function that would say what a held call does (`approval_describe`). It is
  called in the gate's namespace with
  `{ function_id, namespace?, session_id, args, args_withheld?, judged? }` (args
  whole, credentials replaced: values under credential-named keys, values
  the called function's registered request schema marks `writeOnly`, and
  every value when that schema cannot be read or walked through, in which
  case `args_withheld: true` says so and an `allow` holds the call instead
  of letting it run) and must answer
  `{ decision: "allow" | "deny" | "needs_approval", reason?, rule_id?, matched_constraint? }`
  within `policy.timeout_ms` (for all questions about one call; default 2000,
  below 4000 so a hold still fits in the hook's 5000 ms). An answer without a valid `decision` holds the call; no
  answer denies it (`gate_unavailable`), or holds it when the question was the
  judged one (`always_judge`). `approval::evaluate` asks it too, so the policy
  must not change anything when asked; an `approval::*` function
  is refused as the policy.
- **Floor (optional)**: `never` lists function patterns agents may not call
  in any mode (denied even under `full`, whatever the grants); `always_ask`
  lists patterns a person approves every time (held even under `full` and
  `auto`; only an `approved_always` grant for the exact function lets a call
  through, and a call whose first matching inline rule is a `deny`, or that
  no inline rule matches and the policy denies or cannot answer for, stays
  denied); `always_judge` lists patterns whose arguments the policy judges
  first, in every mode, with `judged: true`: its deny denies, its allow goes
  on as if unlisted, anything else holds, and no grant lifts either. A held call a person allowed is the exception: on its resume, a
  later binding of the gate does not ask the policy again, so a policy that
  would now deny it does not stop it; `never`, the configuration-write
  guard and a matching inline deny still do. Patterns use
  the `rules` grammar without `!` or whitespace. A list with a bad pattern is refused whole:
  boot fails on a stored value with one (a `--config` seed with one fails to
  load, which stops a first boot), a reload keeps the last good
  configuration (a `null` entry included), and the schema refuses the common mistakes at the form.
  While one of the lists is non-empty, the gate denies `configuration::set`,
  `ensure`, `register` and `migrate` to agents in every mode, so no agent
  rewrites the entry that holds the floor through them. Anything else that
  can change the stored entry (its files, through a shell) is the
  deployment's to keep away from agents, or in `never`.
  An `approved_always` grant lifts `always_ask` for its function in that
  session whenever it was made, before the function joined `always_ask` too.
  Grants come from `approval::approve-always`: the console's "approve always"
  on a prompt, or any other caller outside an agent's turn that can reach it
  (and anything that can write the `approval_settings` state scope). A pending
  record says why a call was held only through `policy_reason`, the policy's
  own words, so a console cannot single out an `always_ask` prompt. `approval::clear-settings` drops a session's grants.

## What not to do

- **Never expose `approval::*` or `configuration::*` to in-run agents.** An
  agent with `resolve` approves its own calls; with `set_mode` it
  self-escalates to `full`; with `configuration::set` it rewrites the gate's
  entry. The gate's backstop is partial: `human_only_function` denies
  `approval::*` in every mode, and the floor guard denies the
  `configuration::*` writes only while `never`, `always_ask`, `always_judge` or
  `needs_no_human` lists anything; without them only a write to the gate's own
  entry waits for a person. Keep both off agent allow-lists.
- **Don't give agents `list_pending` / `get_pending` either**: read-only and
  redacted (but for the `policy_reason` that `get_pending` returns), but they
  enumerate held calls **across sessions** (same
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
