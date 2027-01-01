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
   RPCs (`set_mode`, `add_always_allow`, `approve_always`, …). Only for a caller
   `deciders` names. An `allow` leaves a single-use receipt the released function
   can take with `approval::receipt::consume`, once an entry other than `*` names
   who allows (see [Approval receipts](#approval-receipts)).
4. **The pending inbox** — an **ephemeral** index of held calls
   (`approval::list-pending` / `approval::get-pending`) plus two event
   functions (`approval::on-pending-created` /
   `approval::on-pending-resolved`) that notification workers and UIs
   observe. `PendingApprovalRecord.kind` (`"function"` |
   `"filesystem_access"`) tells a console which prompt to render.

The worker keeps **no resolved-approval history**: a record exists only while
a call is held (a receipt, in memory, only while the released call runs); every record has an explicit deletion path (resolve, turn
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
its very first registration. A seed that fails to load (it cannot be read,
parsed or validated) is skipped with a warning when an entry is already
stored, as on a restart, and boot goes on with that entry. On a first boot,
with nothing stored, boot fails instead: registering would seed the
built-in defaults, not what the file was for. On a restart the stored entry
wins over a seed that loads, too; when the seed's `never`, `always_ask` or
`policy` differ from it, the gate logs that they were not applied. Change a
running gate's floor with `configuration::set`, not with its seed.

Hold → decide → release, from any client `deciders` admits, by default all but
a few (see [Who decides](#who-decides)); here, `iii call`:

```bash
# A held call shows up in the inbox…
iii call approval::list-pending
# …the whole arguments, when the excerpt says `arguments_complete: false`…
iii call approval::get-pending session_id=s_1 function_call_id=c_1 full_arguments=true
# …a human allows it (the harness runs the released call)…
iii call approval::resolve session_id=s_1 function_call_id=c_1 decision=allow
# …or denies it with a reason the model can adapt to.
iii call approval::resolve session_id=s_1 function_call_id=c_1 decision=deny reason="not on prod"
```

A call can be held again under the same ids, for example for a folder. Send the
`pending_at` of the record the person was shown and the answer settles that hold
only: when the call is held at another time by then, it changes nothing and
returns `resolved: false`. It returns that too when the harness no longer waits
on the call. Without `pending_at` it settles the hold there is.

## Permission model

Per-session mode plus two allow-lists, under a deployment floor no mode
lifts, evaluated in this order (steps 4-7 ported unchanged from the proven
implementation):

1. `approval::*` target → **deny** (`human_only_function`, even under
   `full` — self-escalation defense). `configuration::*` is not human-only:
   see step 2 and [Agent exposure](#agent-exposure)
2. **`never`** match → **deny**, in every mode; no grant lifts it. While
   `never` or `always_ask` lists anything, a configuration write → **deny**
   too, in every mode (`floor_protects_itself`, below)
3. **`always_ask`** match → **hold**, in every mode, unless the first
   inline rule to match the call is a `deny`, or no inline rule matches and
   the `policy` denies it or cannot answer (it stays denied, over any grant:
   the floor only ever makes the gate stricter), or an `approved_always`
   grant covers that exact function (see below for who can make one) and
   the `rules` list is valid as a whole;
   `always_allow`, `allow` rules and a policy `allow` do not lift it
4. mode `full` → allow
5. `approved_always` hit → allow (**every** mode — remembered human decisions)
6. mode `auto` **and** `always_allow` hit → allow (dormant under `manual`)
7. fall through to configuration **`rules`** (first match wins):
   `allow` → allow · `deny` → deny
8. no rule matched: ask the configured **`policy`** function —
   `allow` → allow · `deny` → deny · `needs_approval` → **hold**; a
   reply without a valid `decision` → **hold**; a failed or timed-out call →
   **deny** (`gate_unavailable`). With no `policy` configured → **hold**,
   or allow where the person left the asking to the session's own limits (below)

Step 8 restores the spec's policy step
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
(`skip_auth: true`). The called function's own contract counts too: before
it asks, the gate reads the function's registered request schema
(`engine::functions::info`, within the policy's budget: at most 500 ms, and
at most half of `timeout_ms`), and a value under a property marked
`"writeOnly": true` is replaced as well, however its key is named
(`secrets::set` marks its `value` so). The schema is read in the namespace
the call runs in, and followed through `$ref`, `allOf` / `anyOf` / `oneOf`,
nested properties and array items. When it cannot be read in time, holds a
reference the gate cannot resolve, marks values under keywords the gate does
not follow (`patternProperties`, `if` / `then` / `else`, …), is too large to
walk, or is walked into deeper than 64 levels by the arguments, every
argument value is replaced and only the keys reach the policy, with
`args_withheld: true` on the request; an `allow` from a policy that saw no
values then holds the call instead. A
function that registers no schema is judged by key names alone. When only
some values are withheld, the policy's answer stands: it decides without
them, so a policy that must judge a value should not let it sit under a
credential-named key or a marked property. A function whose worker predates
its marks (a `secrets` older than the one that marks `value`) is judged by
key names only. A
credential inside a value is not caught: a header
in a shell command or a token in a URL reaches the policy as written. Nothing else is clipped or
cut: a policy that judges arguments must see all of them, or a call padded
past a clip would slip by it. It expects

```jsonc
{ "decision": "allow" | "deny" | "needs_approval", "reason": "…", "rule_id": "…", "matched_constraint": { … } }
```

Only `decision` decides, and only as one of those three strings: a reply
without one (a map such as `{"allow": null}` included) holds the call, and an
optional field of the wrong type is dropped, so it never turns a `deny`
into a hold. A `deny` uses the permissions envelope: `rule_id` names the
rule (the policy function's id when the reply has none usable) and `reason`
goes into the message the model sees, both put on one line and clipped to
256 characters; a `matched_constraint`'s field, operator and value reach it
too, each string in them made one line the same way, and a value longer
than that as one clipped line. When the constraint's field names a
credential (`password`, `args.apiKey`) or an argument the contract marks,
its value is replaced by `"<redacted>"`. A failed or timed-out call tells the model only that the
policy did not answer; the error goes to the gate's log. Unknown reply
fields are ignored. The gate waits `timeout_ms` and no longer; the policy call
gets the same deadline and runs as a task of its own, so it still ends there
and drops its waiting reply after the gate has stopped waiting. `approval::evaluate` asks the
policy the same way, so keep a policy free of side effects; for a probe, a
policy `allow` counts as `needs_approval`, since a probe's arguments (a
placeholder, an observer's binding) are not those of the call that will run,
and a policy may judge arguments. With a policy configured, a redelivered
step for a call that is already held finds its pending record and holds
again without asking the policy a second time; two copies of the same step
running at once may both ask it. A stored value that does not parse as a
record counts as held too: the call holds and the policy is not asked. No
one can clear such a value through the gate: the inbox does not show it,
`approval::resolve` does not find it and the purges skip it. The harness
never expires a call a hook holds, so the call waits until its turn is
stopped (`harness::stop`), and the value stays in state until an operator
removes it: `iii call state::delete scope=approval_pending
key=<session_id>/<function_call_id>`. If the read itself fails,
the call is denied (`gate_unavailable`) rather than put to the policy again.
A held call a person allowed, reaching a later binding of the gate in the
same turn, is not put to the policy again either; `never`, the
configuration-write guard and an inline deny still deny it. A call that
`never` (or the configuration-write guard below) denies by then is denied
instead: the floor's denials run before that check, and they run again when
a person allows a held call through `approval::resolve`, which then delivers
the floor's denial instead of running it. Without a policy, a redelivered step
walks the ladder again, as it always has.

Steps 2 and 3 are for functions a deployment keeps away from agents in every
mode (secrets, settings, raw state) or wants a person to approve every time
(a shell, a browser). `never` wins over `always_ask` when both match, and a
call `always_ask` covers is still denied when the first inline rule to match
it is a `deny` (a `deny` an earlier `allow` shadows does not count), or, when
no inline rule matches it, when the `policy` denies it or cannot answer: a
grant does not lift those. Their
patterns use the `rules` grammar without `!` and without whitespace (globs, the `<namespace>/`
qualifier, the same compile errors), and a qualified pattern also covers a
call that names no namespace. A list with an invalid pattern is refused as a
whole: dropping it the way a bad `rules` list is dropped would lift the
floor, so the worker does not boot with it as its stored value, a `--config`
seed with one is a seed that fails to load (above), and a hot reload keeps
the last good configuration. A reload that finds the entry `null` keeps it
too: the built-in default, with empty lists, applies only on a first boot
before anything is stored. The configuration schema
refuses the common mistakes too (`!shell::*`, `*/x`, `peer::…`), so the form
rejects them before they are stored.

The floor protects itself. The human-only check covers only `approval::*`,
so without more an agent in mode `full` could call `configuration::set` on
the gate's own entry and drop `never` and `always_ask`. While either list is
non-empty, the gate denies `configuration::set`, `configuration::ensure`,
`configuration::register` and `configuration::migrate` in every mode and
every namespace, whatever the grants, `rules` or `policy` (rule
`floor_protects_itself`). Reads such as `configuration::get` go through the
ladder as usual. This covers the configuration worker's write functions
only: whatever else can change the stored entry (its files under the `fs`
adapter, through a shell) can drop the floor, so keep those away from agents
or in `never`, as with `state::*` writes below. A person changes the floor
with `configuration::set`, whose
calls do not pass through the gate; the console's form for this entry has
fields for `default_mode`, `grant_reask_limit` and `rules`, not yet for
`never`, `always_ask` or `policy`, and saving it keeps them as they are. With both lists empty the gate does not guard
configuration writes at all.

What lifts `always_ask` is an `approved_always` grant for that exact function
and namespace in the session, whenever it was made: a grant from before the
function was added to `always_ask` lifts it too. A `rules` list that is not
valid as a whole (below) lifts nothing: the call holds, grant or not. Grants are written by
`approval::approve-always`, which a console calls when a person picks
"approve always" on a prompt. The gate denies that function to agents
(human-only), but any caller outside the agent's turn that can reach it, and
anything that can write the `approval_settings` state scope, can make a
grant; keep `state::*` writes away from agents (or in `never`) on a
deployment that relies on `always_ask`. A pending record does not say why a
call was held, so a console cannot tell an `always_ask` hold from any other.
To make a function ask every time again in a session that has a grant for
it, clear the session's settings (`approval::clear-settings`).

`approval::let-through { session_id, limits: true }` is how the person says
once that a conversation's own limits (the harness's `functions.ask`, which
say what runs by itself and what waits for a yes) do the asking in it: a
client calls it for such a conversation, so that a deployment in the default
mode does not ask first, on a card that can't keep the answer. It is no
grant: it answers only the hold of step 8, of a call that `never`,
`always_ask`, the mode and the `rules` all left undecided, with no `policy`
configured and a `rules` list valid as a whole, and only while the harness
says with the call that the session has limits (`limited: true` in the hook's
input and in `approval::evaluate`): it judges the call by them right after the
gate. In such a session the mode is what the limits stand in for, so `manual`
asks about nothing they don't. `limits: false`, or clearing the session's
settings, takes it back. A sub-agent's session is its own: the gate asks
there as before. Only a caller `deciders` names may say it (see
[Who decides](#who-decides)).

| Mode | `never` | `always_ask` | `always_ask` + `approved_always` | `rules` `allow` | `approved_always` | `always_allow` | `rules` `deny` | otherwise (`policy`, else hold) |
|---|---|---|---|---|---|---|---|---|
| `manual` | deny | hold | allow¹ | allow | allow | dormant | deny | policy / hold |
| `auto` | deny | hold | allow¹ | allow | allow | allow | deny | policy / hold |
| `full` | deny | hold | allow¹ | allow | allow | allow | allow | allow |

¹ Unless the `policy` denies it, or the `rules` list is not valid as a whole
(below), which holds the call. An `approval::evaluate` probe of such a call
reports a hold while a policy applies, or while a `rules` line for the
function constrains arguments: the probe's arguments are not the call's,
which may meet a deny or the policy the probe did not.

A call both `always_ask` and a `rules` `deny` cover is denied in every mode,
and so is an `always_ask` call no `rules` entry matches that the `policy`
denies or cannot answer for, granted or not.

One call is part of the floor too: `harness::spawn` that names a `harness`
other than `iii` (a sub-agent in another harness, the harness's
chat-harnesses H32) is **held** for the person in every mode, past an allow
rule, a trust entry, an "approve always" grant and the `policy`'s allow. A
`never` match, a `rules` `deny` (the first rule to match it), or, when no
rule matches, the `policy`'s deny or its failure still deny it. Its agent
runs with the person's own permissions in that harness (their Claude Code
rules), so the person approves each one; the harness starts it only on the
release of this hold. `approval::evaluate` answers `needs_approval` for it
(or `deny`).
In a project without approval-gate, delegation follows the engine's trust
like every other agent call: the harness starts it with no approval, and
its permission questions still come to the person as cards.

Stopping this worker does not turn approvals off. While the gate of a project
is stopped, crashed or updating, agents' calls wait for it, about 10 seconds,
and are then refused until it is back. To go on without approvals, remove the
worker from the project (`compose::remove`). A gate started by hand, which the
project's compose file does not declare, is expected until the harness restarts.

When the configuration entry omits `rules`, the gate denies only this
worker's own `approval::*` surface; every other call **holds**. On startup the
worker seeds/backfills the stored entry so `rules` are editable in the console.

An `allow` rule with `"modes": ["auto"]` and no `args` seeds the auto-mode trust
list: in auto mode its function runs whatever the arguments, before `rules` are
read. One with `args` stays a rule, checked on every call, so in auto mode:

- a `deny` line above it in `rules` wins over it;
- a call its `args` do not cover goes on to the lines below it, then to the
  `policy` function, which may allow or deny it; without one it holds (or the
  chat's own limits judge it, where the person said they do the asking);
- a caller of `approval::evaluate` that cannot show a card (an observer or its
  condition, a restricted read in `mcp-server`) refuses such a call.

The rule decides in chats that stored trust in its function from an earlier
configuration too. An `always_allow` entry marked `seed` does not count while
`rules` has an `allow` with `args` for exactly that pattern that applies in auto
mode (`"modes": ["auto"]`, or no `modes`), or an entry for it the gate cannot
read, and no `allow` with `"modes": ["auto"]` and no `args`; the next change to
that chat's settings removes it. Until then it counts again once that rule is
deleted or becomes a `deny`: to end the trust itself, use
`approval::remove-always-allow` or `approval::clear-settings` for the chat, or
put the function in `never`.

An entry marked `user_click` (from `approval::add-always-allow`) counts as
before. The ADE reads these rules too: update it before the gate, or with it. An
earlier ADE could add such an entry for a rule with `args`, or save the rule
without them, so after the update check `rules` and the `always_allow` lists of
existing chats for a function you meant to limit.

Rule patterns may name an engine namespace: prefix `<namespace>/` to match
one namespace (`laptop/shell::*`); a bare pattern matches every namespace.
The qualifier must be a plain, non-empty namespace: `*/shell::exec` or
`/shell::exec` is a compile error, as is a doubled slash (`laptop//shell::exec`), and the list is then not valid as a whole. Nor is a list with an entry
the gate cannot read (an unknown key, `action`, mode or constraint kind, a
`rule_id` that is not a string). Such a list runs only its readable `deny`
lines (each that compiles), so a typo in one line never loosens another's
deny; the list itself allows nothing (a call a deny line matches is denied,
even one an earlier `allow` shadowed; any other holds), a
grant does not lift `always_ask`, and nothing is seeded into auto mode; mode
`full`, grants and auto-mode trust already stored (but for the `seed` entries
above) still apply as they do before any list, while a session first stored
during that time starts with no auto-mode trust and keeps none after the list is
fixed. The gate logs which entry broke it by its place in the
list, never its content. The
`policy` function is not asked about an unmatched call then (it would decide
calls the broken lines meant to deny); on the `always_ask` path, where it
can only deny, it still is.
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

## Who decides

The engine stamps every call with the name of the connection that made it
(`caller.worker_name`). On iii 0.27.1:

| Caller | Name |
|---|---|
| a call an agent makes through the harness | `harness` |
| a call through `mcp-server` | `mcp-server`, or the name it runs under: compose names it after its container |
| a call through `rbac-proxy` | `rbac-proxy:<...>:<name>`, or `<name>` when the proxy's auth function granted that name in `worker_names` |
| an observer's delivery | `iii-engine` |
| `iii call` | `iii-cli:call`, or `<hostname>:<pid>` when the CLI's telemetry is off (as in CI) |
| a page the console hosts | `browser:` and eight hex characters, new with every connection |
| any other worker | the name it connects under |

The functions that decide for a person (`approval::resolve`,
`approval::approve-always`, `approval::let-through`, `approval::set-mode`,
`approval::add-always-allow`, `approval::remove-always-allow`,
`approval::clear-settings`) accept only a
caller the configuration's `deciders` names, and answer anyone else
`approval/not_a_decider` without changing anything. So does
`approval::get-pending` with `full_arguments: true`.

- **The default is `["*"]`**: every caller except those that never decide. The
  console, `iii call` and every other worker decide as they do without the
  list.
- **`harness`, `mcp-server`, `iii-engine` and every name that starts with
  `rbac-proxy:` never decide**, whatever the list says, and a list that names
  one is refused as a whole. No other name is always refused. A client behind
  `rbac-proxy` that decides for a person needs a fixed name, granted in the
  proxy's `worker_names`. A page the console hosts takes a new name with every
  connection, so behind the proxy it cannot decide.
- **A harness or MCP server under another name can decide by default.** The
  gate knows them by the names `harness` and `mcp-server` alone. One that
  compose named after its container, such as `mcp-server-team`, or that
  `rbac-proxy` granted another name, is a worker like any other to it, and its
  agents can approve calls under `*`. List the connections people decide from
  instead, and leave `*` out.
- **`["iii-cli:call"]`** takes decisions only from `iii call`.
- **A prefix entry** ends in `:` and admits every name that starts with it.
  `browser:` lets the console decide, and with it every page the console
  hosts, any worker's page among them. The gate logs a warning at start and on
  every reload while one is set.
- **A call without a caller name is refused**; call again. A client that
  calls before the engine knows its connection's name can arrive without one.

**A name is a connection, not a person,** and a connection chooses its own:
any worker that can reach the engine can connect as `iii-cli:call`. The list
keeps out callers that use their own names; it is no protection against a
worker that lies about its name. An agent that runs `iii call` itself,
as those behind the `codex`, `devin` and `acp-client` workers can,
arrives under the same name as a person at a terminal, and `deciders` cannot
tell them apart. Neither the default nor `["iii-cli:call"]` keeps such an agent
from deciding. Where one runs, name only connections it cannot use.

`deciders` covers the seven decision functions. It does not cover trust a worker
can change another way: `configuration::set` on this worker's entry (mode
defaults, rules, `always_ask`, `deciders` itself) and `state::set` on the
settings scope (mode, grants). Keep those away from workers you do not trust as
you would a decider. In a session where `approval::let-through` was said, what
asks is up to the harness's own limits, which `deciders` does not cover either.

Once `deciders` is narrowed, any client that decides for a person needs its
connection's name in it: the `telegram-bot` worker's buttons call
`approval::resolve` and `approval::approve-always`, and get
`approval/not_a_decider` unless the list names that worker. `harness-tui`
connects under a new name each time (`harness-tui-<id>`), and so do the iii
apps (`ide-android-<id>`, `ide-apple-<id>`, `iii-desktop-<id>`). A prefix entry
ends in `:`, so only `*` admits those, and they cannot decide once the list is
narrowed.

## Approval receipts

No function can tell from its call whether it was held and allowed: a call
`approval::resolve` released arrives exactly as one an `allow` rule, a grant
or mode `full` let through. Finding the call in `approval::list-pending` is not
approval either: the record is there while the person is still deciding. A
function that wants to know asks from inside its handler:

```bash
iii call approval::receipt::consume session_id=s_1 function_id=pay::send \
  arguments='{"to":"a","amount":10}'
# → { "approved": true, "decided_at": 1765400000000, "decided_by": "iii-cli:call" }   the first time
# → { "approved": false, "refused": "used" }               again while it runs
# → { "approved": false, "refused": "no_allow" }           once it has returned
# → { "approved": false, "refused": "decider_not_named" }  `deciders` is still ["*"]
```

**A receipt is evidence that a named connection allowed exactly this call, not
that a person did.** A connection chooses its own name, and the engine does not
authenticate it. Use a receipt as one check among others: do not let it be the
only guard before an action that cannot be undone, such as a payment or a
message sent as someone.

- **Who issues one.** Only `approval::resolve`, for a held `function` call that
  is allowed there and the floor does not refuse, just before it asks the harness
  to release the call; the harness runs the function during that call. The
  gate withdraws the receipt when the harness call ends, worked or not, or
  when the gate stops waiting for it (an hour, longer than the harness lets a
  call run by default), so the function must ask during its own run, best before
  it does anything. A `deny`, a floor refusal, a grant
  (`approved_always`), mode `full`, an `allow` rule, a policy `allow` and a call
  left to the session's own limits (`approval::let-through`) issue none. "Approve always" releases the held call through `resolve`, so that
  call has one and the later calls the grant lets through do not.
- **Whose allow counts.** Only that of a caller an entry of `deciders` other
  than `*` names (see [Who decides](#who-decides)). With the default `["*"]`
  anyone may decide, so an allow still releases the call but proves nothing:
  `consume` answers `decider_not_named` and takes nothing. `["iii-cli:call"]`
  makes allows from `iii call` count, `["*", "iii-cli:call"]` does so without
  keeping others from deciding.
- **Where.** In the gate's memory, keyed
  `<session_id>/<function_id>/<arguments_digest>`, never in the state worker:
  a state scope is writable by anything that can call `state::set`, so a
  receipt there could be forged. A receipt lives one harness call; a gate that
  stops loses its receipts, which refuses the calls in flight. Turn
  completion and session deletion drop any left over.
- **`consume`.** Takes `{ session_id, function_id, arguments, namespace? }`
  (`session_id` is the harness's `__harness_session` metadata stamp;
  `namespace` is the one the function runs in, absent for the implicit one)
  and answers `{ approved, decided_at?, decided_by?, refused? }`. `decided_by`
  is the caller that recorded the allow, by the name the engine stamps: write
  it down with what the function did. `refused` says why not: `no_allow` (no allow of this function in this session is in
  flight), `used` (an earlier consume took the receipt for these arguments in
  this namespace while its release still runs; once the release ends the
  answer is `no_allow`), `arguments_changed` (this function was
  allowed in this session with other arguments) or `decider_not_named` (this
  call was allowed, by a caller only `*` admits).
  It digests
  `arguments`, then under one lock finds the receipt, checks the namespace and
  removes it: of any number of racing consumes, one answers `true`. Each allow
  issues its own receipt, so two allowed calls with identical arguments in one
  session are never answered `true` more than twice. When their releases
  overlap, one may take the other's receipt, also when a named decider allowed
  only one of them, and the other is refused if the first release ends before
  it asks. An identical call that a grant, mode `full` or the session's limits
  let through while that release runs can take it too. A call from `harness`, `mcp-server` or an
  observer delivery answers `no_allow` and takes nothing; any other caller can spend a receipt (and so refuse a
  call), never make one.
- **The digest.** Taken at hold of the whole arguments as the gate saw them,
  and kept only in the gate's memory: `sha256:<hex>` of their JSON with
  object keys sorted by UTF-8 bytes, no whitespace, an integral number within
  ±2^53 written as an integer (`1.0` as `1`), every other number, string and
  literal as `serde_json` writes it, after leaving out a top-level
  `_caller_worker_id` (the engine adds it to every payload it delivers, so
  a function can pass what it received as is). `{"b":1,"a":[1.0,2]}` and
  `{"a":[1,2],"b":1.0}` have one digest; a changed value does not. It is of
  the arguments before redaction and is not salted, so a short secret among
  otherwise visible arguments could be guessed from it: it is never stored in
  the state worker, shown in the inbox or sent to notification observers.

A function that wants every call held and allowed goes in `always_ask`, which
holds it in every mode, and refuses unless `consume`
answers `approved: true`; calls an "approve always" grant lets through are
then refused too. `consume` answers `false` when the function's arguments are
not the ones the gate held: a later `pre_call` hook changed them, or the
harness stamped them at release (it re-stamps `fs_scope` on `shell::*` /
`coder::*` calls, so a folder grant made while the call waited changes
them). A hook that holds the released call again releases it after the
receipt is gone.

**What a receipt rests on.** At hold the gate keeps its own copy of the call
in memory: the arguments it intercepted, whole, their digest and excerpt,
whether the excerpt is complete and which worker held it. Only a call the
harness's hook holds gets a copy. A receipt is issued only from that copy, for
its digest, and only while the pending record is still that hold's, with the
same turn, function and namespace. The arguments a function sends to `consume`
are compared with the copy's, never with the record's.

A receipt belongs to the first inbox record under a session and call id. A
later hold under the same ids, as when a model reuses its call ids in another
turn, issues none, and a function that needs a receipt refuses that call.

The inbox (`list-pending`, `get-pending`) shows the excerpt,
`arguments_complete` and `held_by` from the copy and marks such a `function`
record `held_by_gate: true`: a named decider's allow of it gives a receipt for
those arguments.
Any other `function` record shows `held_by_gate: false`, and allowing it issues
none, then or later. A prompt built from `approval::on-pending-created` shows what the event
carried when the call was held; it has no `held_by_gate`.

The excerpt clips long strings, collapses deep nesting and hides values under
credential-named keys, while the receipt covers the whole arguments.
`arguments_complete: false` says the excerpt is not the whole of them;
`approval::get-pending` with `full_arguments: true` then returns them whole as
`arguments`, with only the credential-named values hidden, to a caller in
`deciders`, for a call the gate holds.

`approval::gate`, `approval::get-pending` and `approval::receipt::consume`
carry whole arguments, so nobody may observe them, and the gate turns off the
SDK's trace payloads (`III_DISABLE_TRACE_PAYLOADS=1`, unless set otherwise).
An observer of `approval::gate` or `approval::get-pending` from before
receipts observes the two [event functions](#event-functions) instead:
`approval::on-pending-created` for a call that was held and
`approval::on-pending-resolved` for how it ended, both without whole
arguments. A call the gate lets through or denies without holding it has no
event.

**Limits.**

- An agent that runs `iii call` arrives as a person at a terminal does: where
  one runs, name only connections it cannot use (see
  [Who decides](#who-decides)).
- A gate that restarted has no copies: an allow still releases the
  call, without a receipt. Copies are dropped a day after the hold, and past
  10 000 the oldest goes; such a call is like one held before a restart.
- The harness runs the arguments in its turn record, in a public state scope.
  Anything that can write state can swap them, and `consume` then refuses
  (`arguments_changed`). Keep `state::*` writes away from agents, as
  `always_ask` already needs (see [Permission model](#permission-model)).
- The gate remembers which ids were used until it restarts, and the last
  100 000 of them. A later hold under ids it no longer remembers counts as the
  first.
- Two deliveries of one hook step that run at the same time can cost that call
  its receipt.
- An allow of a folder request runs the call again without a receipt.
- Receipts and copies live in one gate process, so run one gate per engine.
- The gate knows the harness by the name `harness`, which a connection chooses
  itself: a worker connected under it while the harness is away gets copies and
  receipts as the harness does. A harness that connects under another name
  (`III_WORKER_NAME`) gets none.
- A receipt is asked for, not enforced: a function that does not call `consume`
  runs as before.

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
| `approval::on-pending-created` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a call was held and its inbox record written (async, off the hook's hot path) | `PendingApprovalRecord & { status: "pending" }` — redacted args, `arguments_complete`, `held_by`, session context: self-sufficient for notification copy |
| `approval::on-pending-resolved` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a pending call left the inbox (exactly once per record) | `PendingResolvedEvent { session_id, turn_id, function_call_id, function_id, outcome: "allow" \| "deny" \| "aborted", reason?, decided_by?, session_metadata?, resolved_at }` — `reason` is the operator's, on deny; `decided_by` is the caller of `approval::resolve`, by the name the engine stamps, absent when no decision settled the call. A call the floor refused although it was allowed says `deny` with the caller that allowed it |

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
- the call's own card still waits for an answer: only an allowed call asks for a
  folder;
- the call was already released for this dir: it carries the dir and is refused
  all the same, or it cannot carry it (a session with no folder of its own: the
  harness stamps no scope there);
- the harness doesn't implement the workspace-grant control plane at all
  (`harness::filesystem::grants` fails) — the watch stands down entirely
  rather than looping.

Resolving a `filesystem_access` record's `allow` decision takes an additional
`grant_scope` (`once` | `session` | `always`, default `once`):

| Scope | Effect |
|---|---|
| `once` | The release carries `extra_roots: [dir]` — trusted for just this one call. |
| `session` | Released like `once`, THEN `harness::filesystem::grant` (durable for the rest of the session) once the harness took the answer — the harness stamps the grant on every subsequent call itself. If the grant call fails, the folder was open for this one call and the next one asks again. |
| `always` | Same as `session`, PLUS a best-effort append of `dir` to the `shell` deployment configuration's `fs.host_roots` (`configuration::get`/`configuration::set {id: "shell"}`). A persist failure is logged and never blocks the release. |

For a call held in another namespace, session and always last one call: the folder grant never reaches this namespace's shell or session roots.
When the harness did not take the answer (the call already runs, or is over), they grant nothing.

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
  },
  "never": ["secrets::*"],         // denied in every mode; no grant lifts it (default [])
  "always_ask": ["shell::*"],      // held in every mode unless "approve always" (default [])
  "deciders": ["*"]                // who may decide (default); see "Who decides"
}
```

`policy.timeout_ms` counts against the gate hook's own 5 s budget
(`harness::hook::on-pre-call`, `fail_closed`): after the policy answers
`needs_approval`, the gate still reads the session and writes the pending
record before it can return `hold`, and past 5 s the harness denies the
call. The gate keeps one deadline for the whole hook: the session read gets
what is left of the 5 s after time is kept back for the write, at most 1 s;
when nothing is left the call is denied (`gate_unavailable`) and no record
is written. So `timeout_ms` must be below 4000 (the schema's `maximum` is
3999), and the default is 2000. An empty `policy.function_id`, an `approval::*` one (asking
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
`resolve` would let an agent approve its own held calls, the settings RPCs
are self-escalation, and a configuration write can rewrite the gate's own
entry. The gate backs up only part of this: its `human_only_function` rule
denies every `approval::*` call, in every mode, and while `never` or
`always_ask` lists anything it denies the `configuration::*` writes
(`set`, `ensure`, `register`, `migrate`) in every mode as well. Without a
floor, a `configuration::*` call goes through the ladder like any other
function, so mode `full`, a grant, an `allow` rule or the policy can let it
through: keeping it off agent allow-lists is then the only defense.
`list_pending` / `get_pending` are read-only and redacted, but they
enumerate held calls **across sessions** — keep them off agent allow-lists
too.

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
