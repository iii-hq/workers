# approval-gate architecture

Reference documentation for the `approval-gate` worker — the policy and
decision surface for human-held function calls specified in
[tech-specs/2026-06-agentic/approval-gate.md](../../tech-specs/2026-06-agentic/approval-gate.md).
These documents are written to be sufficient on their own: a reader (human or
LLM) should be able to maintain the worker or integrate against it without
opening the source.

## Document map

| Document | Audience | Read it when |
|---|---|---|
| [internals.md](internals.md) | Maintainers of this worker | You are changing approval-gate itself: the evaluation order, the pending-record lifecycle, the emit gate, redaction, configuration reload. |
| [integration.md](integration.md) | Authors of other workers / clients | You are building something that calls `approval::*` or observes its event functions — the console, a notification worker, the harness. This file is the handoff contract. |
| [permissions-source.md](permissions-source.md) | Operators / integrators | You need to know where permission truth lives and how harness and the console consume the single `approval-gate` rules list. |

The unit suites beside each module and the engine-backed scenarios in
[../tests/integration.rs](../tests/integration.rs) are the executable
companion: the seven prior-art permission-matrix cases, the fail-closed
rows, and the exactly-once emission contract are all pinned by tests.

## The system in one paragraph

approval-gate decides, for one function call at a time, whether a human must
be involved — and routes the human's answer back to the parked turn. It is a
`pre_call` hook (`approval::gate`, observing `harness::hook::on-pre-call`)
that answers `continue` / `deny` / `hold` from a per-session permission model
(mode + two allow-lists) with an inline config-`rules` fallback and an
optional policy function for calls no rule matched, under a deployment
floor no mode lifts (`never`, `always_ask`); a decision
plane (`approval::resolve` + settings RPCs, only for a caller `deciders` names), where an
allow leaves a single-use receipt the released function can take
(`approval::receipt::consume`), once `deciders` names who allows; and an
**ephemeral** pending inbox (state scope `approval_pending`, two event
functions) that exists only while calls are held. It never executes the held
function itself — on allow it asks the harness to release the call through
its own call pipeline (`harness::function::resolve`, `action: "execute"`); on
deny it delivers an `is_error` result. No decision history is kept: the
transcript and the `approval::on-pending-resolved` event are the audit trail,
and every state record this worker writes has an explicit deletion path
(resolve, turn abort, session delete). Holds do not expire.

```mermaid
flowchart LR
  H[harness call] -- "harness::hook::on-pre-call (sync)" --> G[approval::gate]
  G -- "continue / deny / hold" --> H
  G -- "hold: write record" --> S[(approval_pending)]
  G -. "approval::on-pending-created (async)" .-> N[notification workers / UIs]
  UI[console / inbox UI] -- "approval::resolve" --> R[resolve flow]
  R -- "execute / deliver" --> H
  R -- "delete (emit gate)" --> S
  R -. "approval::on-pending-resolved" .-> N
  C[(configuration entry\napproval-gate)] -. "reactive reload" .-> G
```

## Vocabulary

| Term | Meaning |
|---|---|
| **hold** | The gate's hook answer that parks the call: the harness checkpoints it `pending` with `held_by`, the turn parks, and the inbox record is the human-facing handle. |
| **pending record** | `approval_pending/<session_id>/<function_call_id>` — self-describing, redacted, ephemeral; exists only while the call is held. |
| **emit gate** | The rule that whoever reads the record's live value at deletion (and only them) calls `approval::on-pending-resolved` — exactly-once across racing deletion paths. |
| **mode** | Per-session permission mode: `manual` (default) / `auto` / `full`. |
| **`approved_always`** | Per-session grants from an approval prompt; honoured in **every** mode (remembered human decisions). |
| **`always_allow`** | Curated trust list (seeded from the deployment's `always_allow_seed`); consulted **only in auto mode**, dormant under manual. |
| **approval receipt** | `<session_id>/<function_id>/<arguments_digest>`, in the gate's memory — issued by `approval::resolve` for an allow just before the release, withdrawn when the harness call ends; taken once by `approval::receipt::consume`. Evidence that a connection `deciders` names allowed exactly these arguments, not proof that a person did. |
| **arguments digest** | `sha256:<hex>` of the canonical JSON of a held call's whole arguments (keys sorted, no whitespace, integral numbers as integers, the engine's top-level `_caller_worker_id` left out), kept only in the gate's own copy of the call. |
| **deciders** | The callers, by the name the engine stamps (`caller.worker_name`), whose decisions the gate accepts. Default `*` (every other caller); `harness`, `mcp-server`, `iii-engine` and names starting with `rbac-proxy:` never. |
| **lazy seeding** | Settings records materialize on first mutation only; reads compute effective settings from configuration defaults in memory. |

## Standalone status

The harness contracts this worker uses (`harness::hook::on-pre-call`,
`harness::hook::on-post-call`, `harness::function::resolve`,
`harness::on-turn-completed`) are specified in harness.md. Its observers of
harness functions stay `pending` while the harness is not running and become
active when it registers them: the worker boots and serves its full RPC and
event surface without the harness, and the integration suite fakes it. See
[integration.md § Harness contract](integration.md#harness-contract).
