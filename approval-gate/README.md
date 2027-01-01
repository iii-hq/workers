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
its very first registration. A seed that fails to load (it cannot be read,
parsed or validated) is skipped with a warning when an entry is already
stored, as on a restart, and boot goes on with that entry. On a first boot,
with nothing stored, boot fails instead: registering would seed the
built-in defaults, not what the file was for. On a restart the stored entry
wins over a seed that loads, too; when the seed's `never`, `always_ask`, `always_judge`,
`needs_no_human`, `ask_unmarked_in_full` or `policy` differ from it, the gate logs that they were not applied. Change a
running gate's floor with `configuration::set`, not with its seed.

Hold → decide → release, from any client:

```bash
# A held call shows up in the inbox…
iii call approval::list-pending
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
   `never`, `always_ask`, `always_judge` or `needs_no_human` lists anything, a configuration
   write → **deny** too, in every mode (`floor_protects_itself`, below)
3. **`always_ask`** match → **hold**, in every mode, unless the first
   inline rule to match the call is a `deny`, or no inline rule matches and
   the `policy` denies it or cannot answer (it stays denied, over any grant:
   the floor only ever makes the gate stricter), or an `approved_always`
   grant covers that exact function (see below for who can make one) and
   the `rules` list is valid as a whole;
   `always_allow`, `allow` rules and a policy `allow` do not lift it.
   Before this step, an **`always_judge`** match asks the `policy`, in every
   mode; its `deny` denies, its `allow` goes on here, anything else holds
   ([below](#functions-the-policy-judges-in-every-mode))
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
9. a write to the gate's own configuration entry that all of this allows →
   **hold**, in every mode
10. a call that is still allowed, of a function its own worker marks as
    needing a person (`metadata.needs_human`) → **hold** in `manual` and `auto`,
    and in `full` with `ask_unmarked_in_full`. An
    `approved_always` grant lifts the mark unless it is `"each_time"` or cannot
    be read; `needs_no_human` lifts it always (below)
11. with `ask_unmarked_in_full`, a call that only mode `full` allows, of a
    function without a mark → **hold** (below)

Before the gate asks a person, at whichever step, it asks the functions of
[`ask_first`](#functions-that-answer-before-you), if you named any.

Step 8 restores the spec's policy step
([§ Yaml policy dependency](https://github.com/iii-hq/workers/blob/main/tech-specs/2026-06-agentic/approval-gate.md#yaml-policy-dependency)).
Inline `rules` are the operator's explicit lines and win, but an `allow` does not lift a hold or
deny of a function `always_judge` lists; the policy decides the rest, so it can judge what a glob cannot (a call's arguments,
which functions write). It is also asked about a function that would say what a
held call does (`approval_describe`, below), with `args: { arguments, within_ms }`. `approval::*` targets never reach it.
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
placeholder, an observer's binding) are not those of the call that will run
(unless the caller says so with `exact: true`),
and a policy may judge arguments. With a policy that may be asked about the
call (one with `judged_only` is asked only about `always_judge`), a redelivered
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
the gate's own entry and drop `never`, `always_ask`, `always_judge` and `needs_no_human`. While one of them is
non-empty, the gate denies `configuration::set`, `configuration::ensure`,
`configuration::register` and `configuration::migrate` in every mode and
every namespace, whatever the grants, `rules` or `policy` (rule
`floor_protects_itself`). Reads such as `configuration::get` go through the
ladder as usual. This covers the configuration worker's write functions
only: whatever else can change the stored entry (its files under the `fs`
adapter, through a shell) can drop the floor, so keep those away from agents
or in `never`, as with `state::*` writes below. A person changes the floor
with `configuration::set`, whose
calls do not pass through the gate, or in the console: Settings, General,
Permissions has `always_ask` and `needs_no_human`, and shows `never`. The
console's form for this entry has fields for `default_mode`,
`grant_reask_limit` and `rules`, not for the lists or `policy`, and saving it keeps those as they are.

With `never`, `always_ask`, `always_judge` and `needs_no_human` empty, those functions go through the ladder
as usual, but a write to the gate's own entry that everything else allows waits
for a person, in every mode and past every grant. Otherwise an agent could list a
function in `needs_no_human` with it and so lift its worker's mark. Other entries
are not guarded then. The pending record of such a write carries
`each_time: true`, so a surface offers no "always" for it.

`needs_no_human` (below) belongs to the floor: while it lists anything, the same
guard is on.

What lifts `always_ask` is an `approved_always` grant for that exact function
and namespace in the session, whenever it was made: a grant from before the
function was added to `always_ask` lifts it too. A `rules` list that is not
valid as a whole (below) lifts nothing: the call holds, grant or not. Grants are written by
`approval::approve-always`, which a console calls when a person picks
"approve always" on a prompt. The gate denies that function to agents
(human-only), but any caller outside the agent's turn that can reach it, and
anything that can write the `approval_settings` state scope, can make a
grant; keep `state::*` writes away from agents (or in `never`) on a
deployment that relies on `always_ask`. A pending record says why a call was
held only when the `policy` gave a reason (`policy_reason`), so a console
cannot tell an `always_ask` hold from any other.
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
asks about nothing they don't, but for a function its worker marks as needing
a person and a write to the gate's own configuration entry: those hold here
too. `limits: false`, or clearing the session's
settings, takes it back. A sub-agent's session is its own: the gate asks
there as before. Human-only, as the rest of `approval::*`.

| Mode | `never` | `always_ask` | `always_ask` + `approved_always` | `rules` `allow` | `approved_always` | `always_allow` | `rules` `deny` | otherwise (`policy`, else hold) |
|---|---|---|---|---|---|---|---|---|
| `manual` | deny | hold | allow¹ | allow | allow | dormant | deny | policy / hold |
| `auto` | deny | hold | allow¹ | allow | allow | allow | deny | policy / hold |
| `full` | deny | hold | allow¹ | allow | allow | allow | allow | allow |

In `manual` and `auto`, unless `needs_no_human` lists it, a function its worker
marks (`needs_human`) holds wherever this table says allow, except in the columns
with `approved_always`. There only `"each_time"` and a mark that cannot be read
hold it. `full` doesn't read the mark, unless `ask_unmarked_in_full` is on. Then
it does the same, and its last two columns also hold a function nobody marked,
unless a `rules` line allows the call.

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

### Functions that need a person

A worker says so itself when it registers the function:

```jsonc
{ "id": "mail::send", "metadata": { "needs_human": true } }
```

The gate then holds each call in `manual` and `auto`, past allow rules, trust
entries and the policy's allow. In `full` it runs like any other: that mode is
for people who don't want to be asked (`ask_unmarked_in_full`, below, changes
that). An "approve always" grant for the
function in this session lifts it. The gate reads the mark from the
engine right before it would let a call run, for the namespace the call runs
in; when it cannot read it, the call holds. `approval::evaluate` answers with
an error then (`approval/mark_unavailable`), not with a verdict.

- **`"each_time"` instead of `true`: no "approve always" lifts it,** not even
  one the function got before. The pending record carries `each_time: true`, so
  a surface offers no "always" for it, and `summary`: the first paragraph of the
  function's description as one line of at most 300 characters, for the person
  to read. For what can't be undone.
- **What this very call would do:** a function can name another one in its
  metadata, `approval_describe: "pay::describe"`. When the gate holds a call, for
  whatever reason, it asks that function once, with
  `{ arguments, within_ms }`: the call's arguments and how long the answer still
  counts. A credential, as the `policy` function's request knows them, arrives as
  the string `"<redacted>"` whatever its type was, so read `arguments` loosely.
  When the gate can't follow the function's own schema, any value may be one, and
  it doesn't ask. The answer's
  `summary` ("Send 10 € to Ada") goes on the pending record in place of the
  description, as one line of at most 300 characters. The
  gate asks before anybody said yes, so only a function the same worker connection
  registered, marked `read_only: true` and not `private`, that no `needs_human`,
  `never`, `always_ask` or `deny` rule covers. Where a `policy` function is
  configured and no `allow` rule covers the second function, the gate asks it
  about that one too, and only its `allow` counts; with `judged_only` it doesn't.
  Where `always_judge` lists the second function, the policy has to allow it in
  any case. That time is part of the two seconds. The harness's rules and other `on-pre-call` hooks aren't asked. To keep
  the gate from asking, use `never` or a `deny` rule. Otherwise, and without
  an answer within two seconds, the call waits without the sentence.
  It is the worker's word: the gate doesn't check it, and it can contain what
  else stands in the arguments.
- **`needs_human: false` changes nothing.** A worker can ask for a person, but
  cannot free its own functions from a question this deployment asks. The
  console's menu for a lasting answer offers "Doesn't need me" only for such a
  function. A function without a mark is decided as before.
- **A value the gate doesn't know counts as `"each_time"`,** so a misspelled one
  is the stricter one. The gate logs it.
- **You have the last word.** `always_ask` makes a function ask whatever its
  worker says, and `needs_no_human` ignores the mark. That allows nothing by
  itself: mode, grants, `rules` and `policy` still decide.
- **Mode `full` can ask, about functions nobody marked too:** set
  `ask_unmarked_in_full` (default `false`). A marked function then waits as in
  the other modes, and a call that nothing but the mode allows also waits when
  its function has no mark or `false`. An `allow` line in
  `rules`, an "always" given in the chat and `needs_no_human` are your own word
  about a function, so those calls run. `manual` and `auto` ask about unmarked
  functions either way.
- **A worker can see whether this gate heeds its mark:** the metadata of
  `approval::gate` lists `marks`: `needs_human`, `needs_human:each_time` and
  `approval_describe`. An
  older gate lists none.
- **A mark is the worker's own word, read at that moment.** For a function
  that must ask in any case, in `full` too, use `always_ask`.
- A gate older than this list refuses an entry that has the field, even with an
  empty list: remove the field, not only its entries, before going back to one.
- A tool's own hints (`mcp.annotations`) are no mark.

### Functions that answer before you

A rule of your own can answer before the gate asks you:

```yaml
ask_first:
  - function_id: office-hours::check   # may refuse, or leave it to you
  - function_id: receipts::check
    may_allow: true                    # its allow lets a call run
    functions: ["mail::send"]          # only asked about these (default: all)
    timeout_ms: 1000                   # default 2000, below 4000
```

Right before it would ask you, the gate calls all of them at the same time, with
the `policy`'s request (credentials replaced) plus `mode` and `why` (`no_rule`,
`policy`, `always_ask`, `needs_human`, `unmarked`, `sub_agent` or `gate_settings`). Each answers
`{ decision: "deny" | "needs_approval" | "allow", reason?, rule_id? }`, or `null` when
it has nothing to say.

- **The strictest answer counts:** `deny`, then `needs_approval`, then `allow`. A
  function that fails, is late or answers something else leaves it to you, even
  when another one allows the call.
- **`allow` counts only with `may_allow: true`,** which needs `functions` with exact
  ids, no patterns. It counts for this one call, and only when no rule matched it
  and no `policy` is configured. It lifts neither `always_ask`, a worker's own
  mark, a sub-agent in another harness, a write to the gate's own entry nor a
  `rules` list the gate can't read.
- **An allow doesn't count for what the function didn't see:** when a credential in
  the call was replaced, the gate asks you. It asks you too while any entry of the
  list can't be read; a refusal still counts then.
- **The chat says so:** the call's row reads "Allowed by" and the function, also
  after a reload (`allowed_by` in the `origin` of its result entry).
- **A function with `may_allow` speaks for you.** Name only functions of workers
  you run yourself: it answers in your place.
- All of them together have the 4 seconds the hook can spare, so one that waits for
  a call of its own that is held ends in the question to you.
- They aren't asked about a call that runs or is denied without you, about one you
  already allowed, or by `approval::evaluate`.
- A gate older than this list refuses an entry that has the field: remove it
  before going back to one.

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

### Functions the policy judges in every mode

Some functions need a person only for some arguments: an edit of a document
strangers can read, a web address the model made up. Listing such a function
in `always_ask` asks every time; leaving it to mode `full` never asks. A
function in `always_judge` goes to the `policy` first, in every mode, with the
call's arguments, its session and `judged: true`:

- `needs_approval` holds the call, `deny` denies it. No mode, trust list,
  allow rule or "approve always" grant skips the question or lifts the answer:
  it was given for these arguments, so a person releases one call at a time.
- `allow` lets the gate go on as if the function were not listed, so the list
  never lets a call run that would not have run anyway: in mode `manual` it
  still holds where it would have, and `always_ask` still holds it. A policy
  that is also asked about other calls is asked a second time there, without
  `judged`, in what is left of `timeout_ms`. No answer to that second question
  denies the call, as it does for an unlisted one, so `timeout_ms` has to fit
  both answers.
- **Doubt about the judged question holds.** With no `policy`, one that fails
  or runs late on it, or an answer that cannot be read, the call waits for the
  person, where an unmatched call would be denied: a person can then let it
  run. (Near the largest `timeout_ms` too little of the hook's 5 s
  may be left to write the record; then the call is denied.)
- The first inline rule to match still denies if it is a `deny`, and so does
  `never`, before the policy is asked.

With `policy.judged_only: true` the policy is asked about these functions and
nothing else: every other call is decided as with no policy.

The policy's `reason` for a hold is kept on the pending record as
`policy_reason`, on one line and clipped, so whoever decides reads why it
asks; when the policy saw no argument values it is the gate's own sentence.
This goes for every hold a policy asks for, judged or not, except where
`always_ask` or a sub-agent in another harness holds the call anyway. The reason is
the policy's own text and is not redacted, so only `approval::get-pending`, the
read of this one call, returns it: `approval::on-pending-created` and
`approval::list-pending` leave it out.

`approval::evaluate` answers `needs_approval` where the policy says `allow`,
since a probe's arguments need not be the call's. A caller that runs exactly
the `arguments`, `namespace` and `implicit_namespace` it sends says so with
`exact: true` and is answered as the hook would answer the call.

A gate from before this list refuses a configuration that holds it, as any
unknown field: upgrade every gate that reads the entry first, and remove
`always_judge` and `judged_only` before going back.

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
| `approval::on-pending-resolved` | none; filter on `input.session_id`, `input.session_metadata.<key>` | a pending call left the inbox (exactly once per record) | `PendingResolvedEvent { session_id, turn_id, function_call_id, function_id, outcome: "allow" \| "deny" \| "aborted", reason?, decided_by?, session_metadata?, resolved_at }` — `reason` is the operator's, on deny; `decided_by` the name of the connection the decision came in by |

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
    "timeout_ms": 2000,            // for all questions about one call; default 2000, at most 3999; no answer in time denies (holds, on the judged question)
    "judged_only": false           // true: asked only about the functions in always_judge
  },
  "never": ["secrets::*"],         // denied in every mode; no grant lifts it (default [])
  "always_ask": ["shell::*"],      // held in every mode unless "approve always" (default [])
  "always_judge": ["web::fetch"],  // the policy is asked first in every mode; no answer holds (default [])
  "ask_first": [],                 // functions asked before a person is (default [])
  "needs_no_human": ["mail::draft"], // ignore these functions' own needs_human mark (default [])
  "ask_unmarked_in_full": false    // true: mode full asks about marked functions and those nobody marked (default false)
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
denies every `approval::*` call, in every mode, and while `never`,
`always_ask`, `always_judge` or `needs_no_human` lists anything it denies the `configuration::*` writes
(`set`, `ensure`, `register`, `migrate`) in every mode as well. Without a
floor, a `configuration::*` call goes through the ladder like any other
function, and only a write to the gate's own entry waits for a person on top.
Mode `full`, a grant, an `allow` rule or the policy can let any other through:
keeping it off agent allow-lists is then the only defense.
`list_pending` / `get_pending` are read-only and redacted (but for the
`policy_reason` that `get_pending` returns), but they
enumerate held calls **across sessions** — keep them off agent allow-lists
too.

## Local development & testing

```bash
cargo test                                   # lib suites: pure unit + engine-backed handlers
cargo test --test integration               # engine-backed; self-skips without the engine and state binaries
cargo test --test mark_lookup_bench -- --nocapture   # what reading a function's mark costs a call; self-skips like the above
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
