# approval-gate

The policy and decision surface for human-held function calls
([spec](https://github.com/iii-hq/workers/blob/main/tech-specs/2026-06-agentic/approval-gate.md)). Four surfaces, one
worker:

1. **The gate** — `approval::gate`, a `pre_call` hook. At startup the
   worker observes the harness's `harness::hook::on-pre-call` with it. It
   evaluates per-session mode, allow-lists, inline config `rules` and, when
   one is configured, a policy function, and answers `continue`, `deny`, or
   `hold`.
2. **The filesystem-access watch** — `approval::filesystem-access-watch`, a
   `post_call` hook: the worker observes `harness::hook::on-post-call` with it
   for `shell::*` / `coder::*`. It watches for a jail-scope
   `filesystem_access_request` on a dispatch failure and converts it into a
   `filesystem_access` hold, so the raw rejection does not reach the model.
   See [Folder-access grant watch](#folder-access-grant-watch) below.
3. **The decision plane** — `approval::resolve` plus the per-session settings
   RPCs (`set_mode`, `add_always_allow`, `approve_always`, …). Human/console
   only.
4. **The pending inbox** — an **ephemeral** index of held calls
   (`approval::list-pending` / `approval::get-pending`) plus two event
   functions (`approval::on-pending-created` /
   `approval::on-pending-resolved`) that notification workers and UIs
   observe. `PendingApprovalRecord.kind` (`"function"` |
   `"filesystem_access"`) tells a console which prompt to render.

The worker keeps **no resolved-approval history**: a record exists only while
a call is held; every record has an explicit deletion path (resolve, turn
abort, session delete). The transcript's `function_result` and the calls of
`approval::on-pending-resolved` are the audit trail. Holds do not expire:
they wait until a human resolves or the turn/session is purged.

## Standalone caveat

This worker codes against the harness contracts
(`harness::hook::on-pre-call`, `harness::hook::on-post-call`,
`harness::function::resolve`, `harness::on-turn-completed`,
`harness::filesystem::grant`/`grants` — see harness.md § Hooks / § API
Reference) and session-manager's `session::on-deleted`. Its observers of the
harness and session-manager functions stay `pending` while a sibling is not
running and become active when the sibling registers its function, so start
order does not matter: the worker boots and serves its RPCs either way.
Lacking `harness::filesystem::grant`/`grants` specifically degrades
`approval::filesystem-access-watch` alone (see
[Folder-access grant watch](#folder-access-grant-watch)) — it never holds,
the rest of the worker is unaffected. The `configuration` worker is the one
hard dependency — it is enabled by default in the engine, and a failed
register/fetch aborts boot. The integration suite exercises the harness
surface against in-process fakes and, when the harness binary is available,
the real harness worker.

## Install

```bash
iii call compose::add worker=approval-gate
```

## Quickstart

```bash
cargo build
./target/debug/approval-gate --url ws://127.0.0.1:49134
```

The authoritative config lives in the engine's `configuration` worker (no
committed `config.yaml`); pass `--config <file>.yaml` only to seed the entry on
its very first registration.

Hold → decide → release, from any client:

```bash
# A held call shows up in the inbox…
iii call approval::list-pending
# …a human allows it (the harness runs the released call)…
iii call approval::resolve session_id=s_1 function_call_id=c_1 decision=allow
# …or denies it with a reason the model can adapt to.
iii call approval::resolve session_id=s_1 function_call_id=c_1 decision=deny reason="not on prod"
```

## Permission model

Per-session mode plus two allow-lists, evaluated in this order (ported
unchanged from the proven implementation):

1. `approval::*` / `configuration::*` target → **deny** (`human_only_function`,
   even under `full` — self-escalation defense)
2. mode `full` → allow
3. `approved_always` hit → allow (**every** mode — remembered human decisions)
4. mode `auto` **and** `always_allow` hit → allow (dormant under `manual`)
5. fall through to configuration **`rules`** (first match wins):
   `allow` → allow · `deny` → deny
6. no rule matched: ask the configured **`policy`** function —
   `allow` → allow · `deny` → deny · `needs_approval` → **hold**; a
   reply without a valid `decision` → **hold**; a failed or timed-out call →
   **deny** (`gate_unavailable`). With no `policy` configured → **hold**.

Step 6 restores the spec's policy step
([§ Yaml policy dependency](https://github.com/iii-hq/workers/blob/main/tech-specs/2026-06-agentic/approval-gate.md#yaml-policy-dependency)).
Inline `rules` are the operator's explicit lines and always win; the policy
decides the rest, so it can judge what a glob cannot (a call's arguments,
which functions write). `approval::*` targets never reach it.
The gate calls the policy function in its own namespace with

```jsonc
{ "function_id": "mail::send", "namespace": "laptop", "session_id": "s_1", "args": { /* whole, credentials replaced */ } }
```

`namespace` is omitted when the harness sends none. `args` are the call's
arguments with the values under credential-named keys replaced by
`"<redacted>"`: a key is trimmed, lowercased and stripped of `-` and `_`,
then matched on its ending (`password`, `passcode`, `secret`, `secrets`,
`token`, `jwt`, `bearer`, `apikey`, `privatekey`, `sshkey`, `auth`,
`authorization`, `authheader`, `credentials`, `cookie`, …), so
`accessToken`, `x-api-key` and `Set-Cookie` are caught while `max_tokens`
is not. A page token (`pageToken`, `next_page_token`) is a cursor and stays,
and so does a `true`, `false` or `null` under a credential-named key
(`skip_auth: true`). A credential inside a value is not caught: a header
in a shell command or a token in a URL reaches the policy as written. Nothing else is clipped or
cut: a policy that judges arguments must see all of them, or a call padded
past a clip would slip by it. It expects

```jsonc
{ "decision": "allow" | "deny" | "needs_approval", "reason": "…", "rule_id": "…", "matched_constraint": { … } }
```

Only `decision` decides: a reply without a valid one holds the call, and an
optional field of the wrong type is dropped, so it never turns a `deny`
into a hold. A `deny` uses the permissions envelope: `rule_id` names the
rule (the policy function's id when the reply has none usable) and `reason`
goes into the message the model sees, both put on one line and clipped to
256 characters. A failed or timed-out call tells the model only that the
policy did not answer; the error goes to the gate's log. Unknown reply
fields are ignored. `approval::evaluate` asks the policy the same way, so
keep a policy free of side effects. With a policy configured, a redelivered
step for a call that is already held finds its pending record and holds
again without asking the policy a second time; two copies of the same step
running at once may both ask it. Without a policy, a redelivered step walks
the ladder again, as it always has.

When the configuration entry omits `rules`, the gate denies only this
worker's own `approval::*` surface; every other call **holds**. On startup the
worker seeds/backfills the stored entry so `rules` are editable in the console.

Rule patterns may name an engine namespace: prefix `<namespace>/` to match
one namespace (`laptop/shell::*`); a bare pattern matches every namespace.
The qualifier must be a plain, non-empty namespace: `*/shell::exec` or
`/shell::exec` is a compile error, as is a doubled slash (`laptop//shell::exec`), and the whole rule list is then dropped
(an empty policy): every deny becomes a hold a person can approve, and nothing
becomes an automatic allow.
For a call that names no namespace (an older harness), a qualified `deny`
still matches and a qualified `allow` does not, so it fails closed.
A pattern whose id starts with `hub::` or `peer::` uses a mesh id prefix that
no longer exists. A mesh function keeps its id and lives in the namespace of
its machine: write `<namespace>/<function id>`. `peer::laptop::shell::exec`
becomes `laptop/shell::exec`, `hub::shell::exec` becomes `hub/shell::exec`,
and `peer::*` becomes one rule per machine, such as `laptop/*`. One such rule
stops the whole list from loading, and the gate then asks for every call.
A bare `deny` written for a mesh id's old spelling (`!laptop::shell::exec`,
`!*::shell::pty::*`) still denies the call in another namespace, ahead of
every allow, for now: a call to `shell::exec` in namespace `laptop` is also
checked as `laptop::shell::exec`. An `allow` in that spelling matches nothing,
so the call asks. Write `<namespace>/<pattern>` instead; a later release drops
the old spelling.
"Approve always" grants take no `<namespace>/` qualifier: the namespace is a
separate field and is compared exactly, so a grant never covers another
namespace. The grant's `function_id` is compared exactly too: an approval
prompt stores the held call's own id, and a `*` in it is a plain character (a
grant for `shell::*` allows a call to `shell::*`, never `shell::exec`). A glob
belongs in an `allow` rule or an auto-mode `add-always-allow` entry, both
written by an operator. A grant stored before namespaces existed
covers only the namespace a call without `namespace` runs in. Modes are
unchanged.

## Event functions

Both are private functions: only this worker calls them, anyone may observe
them, and each handler returns the event it is called with. Neither takes
args; observers select events with filters on the event's fields. The worker
calls each function only while something observes it. iii delivers each call
to every observer whose filters match: fire-and-forget, at-most-once (drops
are counted per function and reason) and unordered. Reconcile with one
`approval::list-pending` call after a restart or a gap.

| Function | Args | Called when | Event (`input` and `output`) |
|---|---|---|---|
| `approval::on-pending-created` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a call was held and its inbox record written (async, off the hook's hot path) | `PendingApprovalRecord & { status: "pending" }` — redacted args, session context: self-sufficient for notification copy |
| `approval::on-pending-resolved` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a pending call left the inbox (exactly once per record) | `PendingResolvedEvent { session_id, turn_id, function_call_id, function_id, outcome: "allow" \| "deny" \| "aborted", reason?, session_metadata?, resolved_at }` — `reason` is the operator's, on deny |

A multi-tenant notification worker observes only its own sessions by
filtering on the record's denormalized `session_metadata`, and reads the
event from the envelope's output with `capture: ['output']`:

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

```rust
iii.observe(
    Source::function("approval::on-pending-resolved")
        .filters(json!({ "input.session_id": { "$eq": session_id } }))
        .capture([Capture::Output]),
    "notify::approval-cleared",
);
```

The worker calls each function only while something observes it.

## Folder-access grant watch

When a `shell::*` / `coder::*` call fails with a jail-scope error (`S215`,
`S220`, `C215`, `C220`) whose message carries a `filesystem_access_request=<json>` tail,
`approval::filesystem-access-watch` (a `post_call` hook, observed with
`on_error: "fail_open"` so a crashed/absent watch never turns an
already-decided result into a stuck call) converts the failure into a
`kind: "filesystem_access"` pending record instead of letting the raw denial
reach the model. The record's
`access_request: { requested_root, attempted_path, error_code }` is what the console
shows: "allow access to `requested_root`?".

Before holding, the watch stands down (delivers the original error, no
prompt) whenever:

- the offending dir **is** the session's own workspace (`metadata.working_dir`)
  or under it — that is a harness stamp hole, not something a grant fixes;
- the harness already reports a durable grant covering the dir
  (`harness::filesystem::grants`) — shell rejecting anyway is a store/stamp
  skew, not something a re-ask resolves. This holds only for a call in its
  implicit namespace: the harness stamps a stored grant on those calls only,
  so a call in another namespace is asked for the folder again;
- the user already **denied** this dir earlier in the session
  (`approval_filesystem_access_denied/<session_id>`);
- the call has already been re-asked `grant_reask_limit` times (default `3`,
  configurable — see below);
- the harness doesn't implement the workspace-grant control plane at all
  (`harness::filesystem::grants` fails) — the watch stands down entirely
  rather than looping.

Resolving a `filesystem_access` record's `allow` decision takes an additional
`grant_scope` (`once` | `session` | `always`, default `once`):

| Scope | Effect |
|---|---|
| `once` | The release carries `extra_roots: [dir]` — trusted for just this one call. |
| `session` | `harness::filesystem::grant` first (durable for the rest of the session), THEN release with no `extra_roots` — the harness stamps the grant on every subsequent call itself. Falls back to `once`-style `extra_roots` if the grant call fails, so the user's click still works. |
| `always` | Same as `session`, PLUS a best-effort append of `dir` to the `shell` deployment configuration's `fs.host_roots` (`configuration::get`/`configuration::set {id: "shell"}`). A persist failure is logged and never blocks the release. |

For a call held in another namespace, session and always last one call: the folder grant never reaches this namespace's shell or session roots.

`deny` records the dir in `approval_filesystem_access_denied/<session_id>` (so the same
session won't be re-asked about it again) before delivering a denial whose
default reason mentions folder access specifically (`"user denied folder
access to <dir>"` unless the operator supplies their own).

**Degraded modes** — the watch is entirely additive and fails toward "do
nothing, deliver the original error":

- **No shell `filesystem_access_request` support** (older shell/coder): the ladder never
  finds a hint, so `filesystem-access-watch` never holds — behaves as if it did not
  observe the hook at all.
- **No harness workspace-grant control plane** (older harness): the
  "already granted?" check fails, so every candidate stands down — no holds,
  no prompts, just the original error.
- **Harness/console down when the hook fires**: `on_error: "fail_open"`
  delivers the original error unchanged; nothing is stuck.

## Configuration

The whole config — runtime wiring **and** deployment approval defaults — lives
in the single engine configuration entry **`approval-gate`** (operator-edited
through its explicit form in the Console's global Settings modal; reactive reload, no polling). There is
**no committed `config.yaml`**. On first boot the worker seeds the entry with
the built-in defaults (including `rules`) so the editor is pre-filled; existing
stored values are never overwritten except to add a missing `rules` field.

```jsonc
{
  "default_mode": "manual",        // manual | auto | full — sessions with no stored settings
  "rules": [                       // first match wins; no match → hold
    "!approval::*",
    { "function": "state::get", "action": "allow", "modes": ["auto"] }
  ],
  "grant_reask_limit": 3,          // approval::filesystem-access-watch re-asks per held call before standing down
  "policy": {                      // optional; absent or null → a call no rule matched holds
    "function_id": "policy::check_permissions",
    "timeout_ms": 2000             // default 2000, at most 3999; a slower answer denies the call
  }
}
```

`policy.timeout_ms` counts against the gate hook's own 5 s budget
(`harness::hook::on-pre-call`, `fail_closed`): after the policy answers
`needs_approval`, the gate still reads the session and writes the pending
record before it can return `hold`, and past 5 s the harness denies the call.
So `timeout_ms` must be below 4000 (the schema's `maximum` is 3999), and the
default is 2000. An empty `policy.function_id`, an `approval::*` one (asking
`approval::evaluate` would ask the policy again, without end), or a
`timeout_ms` of 0 or of 4000 and more is refused like any other invalid
value: boot fails, and a hot reload keeps the last good configuration.

`configuration` is a **required boot dependency**: the worker registers the
schema and fetches the authoritative value at startup, and a failed
register/fetch aborts boot (the gate must run on a known, authoritative policy
surface, never a guessed one). When no value is stored yet the built-in
defaults above are seeded and used. **Every field hot-reloads on
`configuration::set` — nothing requires a restart**.

## Agent exposure

Deny **all** `approval::*` and `configuration::*` functions to in-run agents:
`resolve` would let an agent approve its own held calls, and the settings
RPCs are self-escalation (the gate's `human_only_function` rule is the
in-depth backstop). `list_pending` / `get_pending` are read-only and
redacted, but they enumerate held calls **across sessions** — keep them off
agent allow-lists too.

## Local development & testing

```bash
cargo test                                   # lib suites: pure unit + engine-backed handlers
cargo test --test integration               # engine-backed; self-skips without the engine and state binaries
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
./target/debug/approval-gate --manifest      # registry-publish manifest
```

The engine-backed suites spawn a real engine (`III_ENGINE_BIN` or `iii` on
PATH) with its `configuration` worker, run this repo's standalone `state`
worker beside it (`III_STATE_BIN`, built with `cargo build` in `state/`),
register the production surface in-process, and fake sibling RPCs where noted
(`session::get`). With `CARGO_BIN_EXE_harness` pointing at a built harness
binary, `tests/harness_integration.rs` additionally boots the real harness
worker for cross-worker hold / sweep / resolve checks.

```bash
III_ENGINE_BIN=$(command -v iii) III_STATE_BIN=../state/target/debug/state cargo test
```

## Architecture documentation

Deep documentation lives in [architecture/](architecture/):
[internals.md](architecture/internals.md) for maintainers (evaluation order,
the emit-gate deletion mechanics, lazy seeding, engine facts the code
depends on) and [integration.md](architecture/integration.md) for consumers
(the full function and event contract, the harness handoff, deployment
notes, what not to do).
